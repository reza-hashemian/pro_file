import { el } from './dom.js';
import { call } from './backend.js';
import { glyph } from './icons.js';
import { t, num, size, date, errorText, duration } from './i18n.js';
import { ask, showError, toast } from './dialogs.js';
import { openPage, reveal } from './panel.js';
import { nameOf as diskName } from './sidebar.js';

/* Kept while the page is closed: a full scan takes hours. */
const scans = new Map(); // drive device → { id, event, paused }
const checks = new Map(); // volume device → true | false | 'busy'
let shown = null; // { device, report, parts }
let actions = { go() {}, disks: () => [], changed() {} };

export const setActions = next => { actions = next; };

/** Opens the page for the drive that holds this volume. */
export async function openHealth(device) {
  if (shown?.device === device) {
    reveal(shown.page);
    return refresh();
  }
  const mine = { device, body: el('div.health', {}, el('p.wait', {}, t('h-reading'))) };
  mine.page = openPage('health', t('health'), mine.body, () => { if (shown === mine) shown = null; });
  shown = mine;
  await refresh();
}

/** What is on the page stays until the new report is here. */
async function refresh() {
  const mine = shown;
  if (!mine) return;
  try {
    mine.report = await call('health', { device: mine.device });
  } catch (error) {
    mine.body.replaceChildren(el('p.wait', {}, errorText(error)));
    return;
  }
  if (shown === mine) draw();
}

/** The small boot partition is part of the system too, but not "the" system disk. */
const nameOf = volume => volume.label || (volume.system && volume.fs !== 'vfat' ? t('root') : volume.device);

function draw() {
  const { report: { drive, findings, verdict, first, log, strays }, body } = shown;
  const smart = drive.smart;
  const kind = drive.spinning === true ? t('h-hdd') : drive.spinning === false ? t('h-ssd') : drive.bus.toUpperCase();
  const top = body.scrollTop;

  const facts = el('dl.facts');
  const fact = (label, value) => value != null && facts.append(el('dt', {}, label), el('dd', {}, value));
  if (smart) {
    fact(t('h-hours'), smart.hours != null ? t('hours', { n: smart.hours }) : null);
    fact(t('h-temperature'), smart.temperature != null ? t('h-degrees', { n: smart.temperature }) : t('h-no-temperature'));
    fact(t('h-life'), smart.life != null ? t('h-percent', { n: smart.life }) : null);
    fact(t('h-reallocated'), num(smart.reallocated));
    fact(t('h-unreadable'), num(Math.max(smart.pending, smart.uncorrectable)));
  }
  fact(t('h-log'), log == null ? t('h-log-closed') : num(log));
  if (first && smart) fact(t('h-since'), date(first.time * 1000));

  body.replaceChildren(...[
    el('div.verdict.' + verdict, {}, glyph('disk'), el('div', {},
      el('b', {}, t(`h-is-${verdict}`)),
      el('p', {}, [drive.model, size(drive.size), kind].filter(Boolean).map(part => el('bdi', {}, part))))),
    findings.length > 0 && el('ul.findings', {}, findings.map(f => el('li.' + f.level, {},
      el('b', {}, t(`f-${f.code}`, { n: f.n, name: nameOf(drive.volumes.find(v => v.device === f.device) ?? drive.volumes[0] ?? {}) })),
      el('p', {}, t(`a-${f.code}`))))),
    strays.length > 0 && el('ul.findings', {}, el('li.watch', {}, el('b', {}, t('f-strays')), el('p', {}, t('a-strays')),
      strays.map(s => el('button.link', { dir: 'ltr', onclick: () => actions.go(s.path) }, s.name)))),
    el('h4', {}, t('h-facts')), facts,
    el('h4', {}, t('h-volumes')), drive.volumes.filter(v => v.fs !== 'swap').map(volumeRow),
    el('h4', {}, t('h-surface')), surface(drive),
  ].flat().filter(Boolean));
  body.scrollTop = top;
}

function volumeRow(volume) {
  const result = checks.get(volume.device);
  const busy = result === 'busy';
  const state = busy ? t('h-checking') : result === true ? t('h-fs-good') : result === false ? t('h-fs-bad')
    : volume.lock ? t(`l-${volume.lock}`) : t('h-fs-unknown');
  const checkable = volume.check && (volume.online || volume.lock !== 'system');
  return el('div.volume', {},
    el('div', {}, el('div.title', {}, el('b', { dir: 'auto' }, nameOf(volume)), el('small', {}, `${volume.fs} ${volume.device}`)), el('p', {}, state)),
    volume.mounted && !volume.system && el('button.btn', { onclick: () => rescue(volume) }, t('h-rescue')),
    checkable && el('button.btn', { disabled: busy, onclick: () => check(volume) }, t('h-check')),
    checkable && el('button.btn', { disabled: busy || !!volume.lock, title: volume.lock ? t(`l-${volume.lock}`) : null, onclick: () => repair(volume) }, t('h-repair')));
}

/** Runs `work` while the volume is not mounted, and mounts it again after. */
async function detached(volume, work) {
  const { device } = volume;
  const mounted = volume.mounted && !volume.online;
  checks.set(device, 'busy');
  redraw();
  let result;
  try {
    if (mounted) await call('unmount', { device });
    try {
      result = await work();
    } finally {
      if (mounted) await call('mount', { device }).catch(showError);
    }
  } catch (error) {
    showError(error);
  }
  if (typeof result === 'boolean') checks.set(device, result);
  else checks.delete(device);
  actions.changed();
  refresh();
  return result;
}

const redraw = () => { if (shown?.report) draw(); };

async function check(volume) {
  if (volume.mounted) {
    const sure = await ask({
      title: t('h-check-title', { name: nameOf(volume) }), text: t(volume.online ? 'h-check-online' : 'h-check-text'), list: [volume.check], code: true,
      buttons: [{ label: t('cancel'), value: false }, { label: t('h-check'), value: true, style: 'main' }],
    });
    if (!sure) return;
  }
  await detached(volume, () => call('health_check', { device: volume.device }));
}

async function repair(volume) {
  const sure = await ask({
    title: t('h-repair-title', { name: nameOf(volume) }),
    text: t(volume.online ? 'h-repair-online' : volume.fs === 'ntfs' ? 'h-repair-ntfs' : 'h-repair-text'), list: [volume.repair], code: true,
    buttons: [{ label: t('cancel'), value: false, style: 'main' }, { label: t('h-repair'), value: true, style: 'danger' }],
  });
  if (!sure) return;
  const done = await detached(volume, () => call('health_repair', { device: volume.device, command: volume.repair }));
  if (done != null) toast(t(done ? 'h-repaired' : 'h-not-repaired'));
}

async function rescue(volume) {
  const others = actions.disks().filter(d => d.path && !shown.report.drive.volumes.some(v => v.device === d.device));
  const to = await ask({
    title: t('h-rescue-title', { name: nameOf(volume) }), text: t(others.length ? 'h-rescue-text' : 'h-rescue-nowhere'),
    buttons: [{ label: t('cancel'), value: null }, ...others.map(d => ({
      label: t('h-rescue-to', { name: d.system ? t('home') : diskName(d), free: size(d.free) }), value: d.system ? actions.home() : d.path,
    }))],
  });
  if (!to) return;
  try {
    await call('health_rescue', { device: volume.device, to });
    toast(t('h-rescue-started'));
  } catch (error) {
    showError(error);
  }
}

/** The summary once a rescue has ended. */
export async function rescued({ to, files, damaged, lost }) {
  const open = await ask({
    title: t('h-rescued', { n: files }),
    text: damaged || lost ? t('h-rescued-some', { damaged, lost }) : t('h-rescued-all'),
    buttons: [{ label: t('ok'), value: false }, { label: t('h-show'), value: true, style: 'main' }],
  });
  if (open) actions.go(to);
}

/* ---------- surface ---------- */

function surface(drive) {
  const scan = scans.get(drive.device);
  const box = el('div.surface');
  shown.surface = { box, drive: drive.device };
  if (!scan) {
    box.append(el('p', {}, t('h-surface-text')), el('div.acts', {},
      el('button.btn', { onclick: () => start(drive, true) }, t('h-quick')),
      el('button.btn', { onclick: () => start(drive, false) }, t('h-full'))));
    return box;
  }
  shown.surface.squares = el('div.squares', { role: 'img', 'aria-label': t('h-surface') }, Array.from({ length: 400 }, () => el('i')));
  shown.surface.text = el('p');
  shown.surface.more = el('div');
  box.append(shown.surface.squares,
    el('div.legend', {}, ['good', 'slow', 'bad'].map(k => el('span', {}, el('i.' + k[0]), t(`h-${k}`)))),
    shown.surface.text, shown.surface.more);
  updateScan(scan);
  return box;
}

async function start(drive, quick) {
  const device = drive.volumes[0].device;
  try {
    // Events can arrive before the answer does.
    scans.set(drive.device, { quick, device, event: null });
    redraw();
    const id = await call('health_scan', { device, quick });
    const scan = scans.get(drive.device);
    if (scan) scan.id = id;
  } catch (error) {
    scans.delete(drive.device);
    showError(error);
  }
  redraw();
}

export function scanEvent(event) {
  const key = [...scans.keys()].find(k => scans.get(k).id === event.id || (scans.get(k).id == null && scans.get(k).device === event.device));
  const scan = scans.get(key);
  if (!scan) return;
  if (event.state === 'cancelled') scans.delete(key);
  else if (event.state === 'failed') {
    scans.delete(key);
    showError(event.error);
  } else scan.event = event;
  if (event.state === 'done' && !shown) toast(t(event.bad ? 'h-scan-bad' : 'h-scan-good', { n: size(event.bad) }));
  if (shown?.surface?.drive !== key) return;
  if (scans.has(key) && shown.surface.squares) updateScan(scan);
  else redraw();
}

function updateScan(scan) {
  const { squares, text, more } = shown.surface;
  const event = scan.event;
  if (!event) {
    text.textContent = t('h-starting');
    return;
  }
  [...event.map].forEach((letter, i) => {
    const wanted = letter === '.' ? '' : letter;
    if (squares.children[i].className !== wanted) squares.children[i].className = wanted;
  });
  const running = event.state === 'running';
  const left = event.speed ? (event.total - event.read) / event.speed : 0;
  text.textContent = running
    ? t('h-scan-running', { done: size(event.read), all: size(event.total), speed: size(event.speed), left: duration(left) })
    : t(event.bad ? 'h-scan-bad' : event.slow ? 'h-scan-slow' : 'h-scan-good', { n: event.bad ? size(event.bad) : event.slow });
  if (scan.drawn === `${event.state}${scan.paused}` && more.childElementCount) return;
  scan.drawn = `${event.state}${scan.paused}`;
  const act = action => call('job', { id: event.id, action });
  more.replaceChildren(...(running
    ? [el('div.acts', {},
      el('button.btn', { onclick: () => { scan.paused = !scan.paused; act(scan.paused ? 'pause' : 'resume'); updateScan(scan); } }, t(scan.paused ? 'resume' : 'pause')),
      el('button.btn', { onclick: () => act('cancel') }, t('stop')))]
    : [
      event.files?.length && el('p', {}, t('h-scan-files')),
      event.files?.length && el('ul.paths', {}, event.files.slice(0, 200).map(f => el('li', { dir: 'ltr' }, f))),
      event.unknown && el('p', {}, t('h-scan-unknown')),
      el('div.acts', {}, el('button.btn', { onclick: () => { scans.delete(shown.surface.drive); redraw(); } }, t('h-again'))),
    ]).filter(Boolean));
}
