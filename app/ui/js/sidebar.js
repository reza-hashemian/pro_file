import { $, el } from './dom.js';
import { t, size, duration } from './i18n.js';
import { call } from './backend.js';
import { glyph } from './icons.js';
import { showError } from './dialogs.js';
import { isInside } from './paths.js';
import { allTags, dot } from './tags.js';

export const TRASH = 'trash:';
export const TAG = 'tag:';
let places = [];
let disks = [];
let verdicts = {};
const mounting = new Set(); // Devices being connected; a slow disk takes seconds.

export const allDisks = () => disks;
export const allPlaces = () => places;

/** How the disks are doing. Not on every system, so a failure stays silent. */
export async function refreshHealth() {
  verdicts = await call('health_all').catch(() => ({}));
}

export function setPlaces(list) {
  places = list;
}

export async function refreshDisks() {
  try {
    disks = await call('disks');
  } catch (error) {
    showError(error);
  }
}

/** Windows disks have a letter, and often nothing else. */
export const nameOf = disk => (disk.path === '/' ? t('root')
  : /^[a-z]:$/i.test(disk.device ?? '') ? `${disk.name || t(disk.system ? 'root' : 'localDisk')} (\u2066${disk.device}\u2069)` : disk.name);

export const diskOf = path => disks
  .filter(d => d.path && isInside(path, d.path))
  .sort((a, b) => b.path.length - a.path.length)[0];

/** `go(path, newTab)` opens a place. `current` is the path being shown.
 * `health(device)` opens the disk page, `more(event, disk, eject)` its menu,
 * `tagMenu(event, tag)` that of a tag. */
export function drawSidebar(current, { go, redraw, health, more, connect, tagMenu, newTag }) {
  const known = current === TRASH || current.startsWith(TAG) || places.some(p => p.path === current);
  // Deep inside a disk, that disk stays marked.
  const at = known ? current : diskOf(current)?.path ?? current;
  const place = (icon, label, path, extra, cls = '') => el('div.place' + cls + (path === at ? '.on' : ''), {
    'aria-current': path === at ? 'true' : null,
    role: 'button', tabIndex: 0, title: label.textContent ?? label,
    'data-drop': path !== TRASH ? path : null,
    'data-trash': path === TRASH,
    onclick: e => go(path, e.ctrlKey || e.metaKey),
    onauxclick: e => e.button === 1 && go(path, true),
    onkeydown: e => e.key === 'Enter' && go(path),
  }, glyph(icon), label instanceof Node ? label : el('span', {}, label), extra);

  const nodes = [el('h2', {}, t('places'))];
  for (const { kind, path } of places) nodes.push(place(kind, t(kind), path));
  nodes.push(place('trash', t('trash'), TRASH));
  nodes.push(el('div.palette-tags', {}, allTags().map(tag => {
    const node = dot('button', tag, { onclick: e => go(TAG + tag, e.ctrlKey || e.metaKey), oncontextmenu: e => tagMenu(e, tag) });
    node.classList.toggle('on', current === TAG + tag);
    return node;
  }), el('button.more', { title: t('tag-new'), 'aria-label': t('tag-new'), onclick: newTag }, glyph('add'))));
  nodes.push(el('h2', {}, t('disks'), el('button', { title: t('connect'), 'aria-label': t('connect'), onclick: connect }, glyph('add'))));
  for (const disk of disks) {
    const label = nameOf(disk);
    const change = async (action, event) => {
      event?.stopPropagation();
      try {
        await call(action, { device: disk.device });
      } catch (error) {
        showError(error);
      }
      await refreshDisks();
      redraw();
      return disks.find(d => d.device === disk.device)?.path;
    };
    if (!disk.path) {
      const waiting = mounting.has(disk.device);
      const mount = async () => {
        if (mounting.has(disk.device)) return;
        mounting.add(disk.device);
        redraw();
        const path = await change('mount').finally(() => mounting.delete(disk.device));
        if (path) go(path);
        else redraw();
      };
      nodes.push(el('div.place.disk.off' + (waiting ? '.waiting' : ''), {
        role: 'button', tabIndex: 0, title: `${label}: ${t(waiting ? 'mounting' : 'notMounted')}`, 'aria-busy': String(waiting),
        onclick: mount, onkeydown: e => e.key === 'Enter' && mount(),
      }, glyph('disk'), el('span', {}, label, el('small', {}, t(waiting ? 'mounting' : 'notMounted'))), waiting && el('i.spin')));
      continue;
    }
    const canEject = disk.network || disk.eject;
    const leave = async event => {
      event?.stopPropagation();
      await call('disconnect', { path: disk.path }).catch(showError);
      await refreshDisks();
      redraw();
    };
    const eject = disk.network ? leave : event => change('unmount', event);
    const verdict = verdicts[disk.device];
    const extra = [
      ['watch', 'bad'].includes(verdict) && el('button.dot.' + verdict, {
        title: t(`h-is-${verdict}`), 'aria-label': t(`h-is-${verdict}`), onclick: e => { e.stopPropagation(); health(disk.device); },
      }),
      canEject && el('button.eject', { title: t('eject'), 'aria-label': t('eject'), onclick: eject }, glyph('eject')),
    ];
    const used = disk.total ? 1 - disk.free / disk.total : 0;
    const fill = el('i');
    fill.style.width = `${Math.round(used * 100)}%`;
    const text = el('span', {}, el('b', {}, label), !disk.network && el('small', {}, t('free', { size: size(disk.free) })));
    const node = place(disk.network ? 'server' : 'disk', text, disk.path, [...extra, !disk.network && el('div.use' + (used > 0.9 ? '.full' : used > 0.75 ? '.much' : ''), {}, fill)], disk.network ? '' : '.disk');
    node.title = disk.network ? label : `${label}: ${t('freeOf', { free: size(disk.free), all: size(disk.total) })}`;
    node.addEventListener('contextmenu', e => more(e, disk, canEject ? eject : null));
    nodes.push(node);
  }
  $('#places').replaceChildren(...nodes);
}

/* Running copies and moves. */
const jobs = new Map();

export const working = () => jobs.size > 0;

/** Ends when every job has cleaned up after itself. */
export async function stopJobs() {
  for (const id of jobs.keys()) call('job', { id, action: 'cancel' }).catch(() => {});
  while (working()) await new Promise(done => { setTimeout(done, 50); });
}

/** Returns the job once it has ended. */
export function jobEvent(event) {
  const now = performance.now();
  let job = jobs.get(event.id);
  if (event.state !== 'running') {
    clearTimeout(job?.timer);
    job?.node?.remove();
    jobs.delete(event.id);
    return event;
  }
  if (!job) {
    job = { speeds: [], at: now, bytes: 0, paused: false };
    // Most jobs are over before anyone could read a progress bar.
    job.timer = setTimeout(() => { job.node = card(event.id, job); $('#jobs').append(job.node); update(job); }, 400);
    jobs.set(event.id, job);
  }
  job.event = event;
  if (now - job.at > 500) {
    job.speeds.push((event.progress.bytes - job.bytes) / ((now - job.at) / 1000));
    if (job.speeds.length > 60) job.speeds.shift();
    job.at = now;
    job.bytes = event.progress.bytes;
  }
  if (job.node) update(job);
  return null;
}

function card(id, job) {
  const pause = el('button', { title: t('pause'), onclick: () => {
    job.paused = !job.paused;
    job.at = performance.now();
    call('job', { id, action: job.paused ? 'pause' : 'resume' });
    pause.title = t(job.paused ? 'resume' : 'pause');
    pause.replaceChildren(glyph(job.paused ? 'play' : 'pause', 'ico'));
    update(job);
  } }, glyph('pause', 'ico'));
  const stop = el('button', { title: t('stop'), onclick: () => call('job', { id, action: 'cancel' }) }, glyph('close', 'ico'));
  const graph = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  graph.setAttribute('class', 'speed');
  graph.setAttribute('viewBox', '0 0 60 20');
  graph.setAttribute('preserveAspectRatio', 'none');
  const path = document.createElementNS('http://www.w3.org/2000/svg', 'path');
  path.setAttribute('fill', 'currentColor');
  graph.append(path);
  job.parts = { title: el('b'), bar: el('i'), text: el('small'), path };
  return el('div.job', {}, el('div.head', {}, job.parts.title, pause, stop), el('div.line', {}, job.parts.bar), graph, job.parts.text);
}

function update(job) {
  const { event: { label, count, progress: p }, parts, speeds } = job;
  parts.title.textContent = t(`job-${label}`, { n: count });
  const done = p.total_bytes ? p.bytes / p.total_bytes : p.total_files ? p.files / p.total_files : 0;
  parts.bar.style.width = `${Math.min(100, done * 100)}%`;
  const top = Math.max(...speeds, 1);
  const points = speeds.map((s, i) => `L${60 - speeds.length + i} ${20 - (Math.max(0, s) / top) * 19}`);
  parts.path.setAttribute('d', points.length > 1 ? `M${60 - speeds.length} 20${points.join('')}L59 20z` : '');
  const recent = speeds.slice(-6);
  const speed = recent.reduce((a, b) => a + b, 0) / (recent.length || 1);
  const writing = p.total_files > 0 && p.files === p.total_files && !p.current && label === 'backup';
  parts.text.textContent = job.paused ? t('paused') : writing ? t('saving')
    : speed > 0 ? [`${size(speed)}/s`, t('left', { t: duration((p.total_bytes - p.bytes) / speed) })].join(document.documentElement.lang === 'fa' ? '، ' : ', ')
      : p.current;
}
