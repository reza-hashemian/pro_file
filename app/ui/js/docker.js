import { el } from './dom.js';
import { call } from './backend.js';
import { glyph } from './icons.js';
import { t, num, date, size, roughly, errorText } from './i18n.js';
import { ask, menu, showError, toast } from './dialogs.js';
import { inFront, openPage, reveal } from './panel.js';
import { baseName } from './paths.js';
import { choose } from './chooser.js';

/* Docker Compose, beside the files: what runs, what it uses, its logs and buttons. */
let settings = {};
let save = () => {};
let actions = { redraw() {}, go() {}, show() {}, home: () => '/' };
let here = null; // The Compose files that belong to the folder on screen, with counts.
let newest = 0;
let page = null;

const MOST_LINES = 5000;
const PAST = 40; // Points in the little chart.

export function startDocker(kept, keep, next) {
  [settings, save, actions] = [kept, keep, next];
}

/* ---------- the folder on screen ---------- */

/** Asks quietly whether the folder has something for Docker: no errors, no questions. */
export async function dockerLook(path) {
  const id = ++newest;
  const near = settings.docker !== false && path ? await call('docker_near', { path }).catch(() => null) : null;
  if (id !== newest) return;
  const same = near && here?.path === near.path;
  here = near && { ...near, counts: same ? here.counts : null };
  actions.redraw();
  if (!near) return;
  const counts = await call('docker_count', { path: near.path }).catch(() => null);
  if (id !== newest) return;
  here.counts = counts;
  actions.redraw();
}

export function dockerChip() {
  if (!here) return null;
  const { counts, path } = here;
  return el('button.git-chip.docker-chip', { title: t('d-chip', { name: `\u2068${here.name}\u2069` }), onclick: () => openDocker(path) }, glyph('docker'), t('docker'),
    counts?.count > 0 && el(`span.pill${counts.on ? '.good' : ''}`, {}, t('d-n-on', { on: counts.on, n: counts.count })));
}

export function toggleDocker(path) {
  settings.docker = settings.docker === false;
  save();
  dockerLook(path);
}

/* ---------- the page ---------- */

const button = (label, run, style = '', off = false, icon) => el(`button.btn${style}`, { onclick: run, disabled: off }, icon && glyph(icon), el('span', {}, label));
const tool = (icon, label, run, off = false) => el('button.tool', { title: label, 'aria-label': label, onclick: run, disabled: off }, glyph(icon));
const ltr = text => el('bdi', { dir: 'ltr' }, text);
const running = c => ['running', 'restarting', 'paused'].includes(c.state);

export async function openDocker(path) {
  // A project from elsewhere, or none at all, is no reason to stay.
  const stays = page?.path === path && (page.busy || (page.folders?.length && !page.project && !page.loose && page.view !== 'all'));
  if (stays) {
    reveal(page.shown);
    return refresh(page);
  }
  const mine = {
    path, view: 'services', body: el('div.health.git.docker'), folders: null, files: [], project: null,
    stack: null, containers: null, usage: new Map(), nodes: new Map(), open: null, details: new Map(),
    output: null, log: null, exec: new Map(), command: '', networks: null, volumes: null, sizes: new Map(), copy: null,
  };
  mine.shown = openPage('docker', t('docker'), mine.body, () => {
    forgetLog(mine);
    clearTimeout(mine.timer);
    if (page === mine) page = null;
  });
  page = mine;
  draw();
  try {
    mine.folders = await call('docker_files', { path });
  } catch (error) {
    mine.problem = error;
    mine.folders = [];
  }
  if (page !== mine) return;
  // The folder on screen counts more than what lies below it.
  const [first] = mine.folders;
  if (!first) return showAll();
  const kept = settings.dockerFiles?.[first.path]?.filter(f => first.files.some(one => one.path === f));
  mine.files = kept?.length ? kept : [first.files[0].path];
  await refresh(mine);
  tick(mine);
}

const stackOf = mine => ({ files: mine.files, project: mine.project });

/** Reads the files and the containers again. */
async function refresh(mine = page) {
  if (!mine || (!mine.files.length && !mine.loose)) return;
  const asked = mine.asked = (mine.asked ?? 0) + 1;
  const current = () => page === mine && asked === mine.asked;
  try {
    if (mine.loose) {
      const containers = await call('docker_containers', { stack: {} });
      if (!current()) return;
      [mine.stack, mine.containers] = [{ project: null, services: [], volumes: [], warnings: [] }, containers];
    } else {
      const stack = await call('docker_stack', { stack: stackOf(mine) });
      if (!current()) return;
      [mine.stack, mine.containers] = [stack, stack.containers];
    }
    mine.problem = null;
  } catch (error) {
    if (!current()) return;
    mine.problem = error;
  }
  draw();
}

/** Containers alone, without reading the files again: this happens often. */
async function look(mine) {
  if (!mine.stack || mine.busy) return;
  const asked = mine.asked;
  const containers = await call('docker_containers', { stack: { project: mine.stack.project } });
  if (page !== mine || asked !== mine.asked) return;
  const before = JSON.stringify(mine.containers);
  mine.containers = containers;
  if (JSON.stringify(containers) === before) return;
  if (here) dockerLook(here.path); // The number in the status bar.
  if (['services', 'network', 'data'].includes(mine.view)) draw();
  if (mine.view === 'network') readNetworks(mine);
  if (mine.view === 'data') readVolumes(mine);
}

async function measure(mine) {
  const ids = (mine.containers ?? []).filter(running).map(c => c.id);
  const rows = ids.length ? await call('docker_stats', { ids }) : [];
  if (page !== mine) return;
  const next = new Map();
  for (const row of rows) {
    const past = mine.usage.get(row.id)?.past ?? [];
    next.set(row.id, { ...row, past: [...past, row.cpu].slice(-PAST) });
  }
  mine.usage = next;
  showUsage(mine);
}

/** Looks again while the page is on screen, and rests when it is not. */
function tick(mine) {
  clearTimeout(mine.timer);
  mine.timer = setTimeout(async () => {
    if (page !== mine) return;
    if (inFront(mine.shown) && !document.hidden && mine.view !== 'all' && mine.containers) {
      // A container can go away in between. The next look knows.
      await look(mine).catch(() => {});
      if (mine.view !== 'output') await measure(mine).catch(() => {});
    }
    if (page === mine) tick(mine);
  }, mine.usage.size ? 2500 : 600);
}

/* ---------- drawing ---------- */

function draw() {
  const mine = page;
  if (!mine) return;
  const { body, view } = mine;
  if (view === 'logs' && mine.log && body.contains(mine.log.box)) return; // It writes its own lines.
  const at = body.scrollTop;
  const field = body.contains(document.activeElement) && document.activeElement.dataset.keep ? document.activeElement : null;
  const [from, to] = [field?.selectionStart, field?.selectionEnd];
  mine.nodes.clear();
  body.classList.toggle('filled', view === 'logs' || view === 'output');
  body.replaceChildren(...content(mine).flat(3).filter(Boolean));
  body.scrollTop = at;
  const next = field && body.querySelector(`[data-keep="${field.dataset.keep}"]`);
  next?.focus();
  next?.setSelectionRange?.(from, to);
  showUsage(mine);
}

function content(mine) {
  if (mine.view === 'all') return allView(mine);
  if (!mine.stack && !mine.problem) return [el('div.wait', {}, el('i.spin'), el('b', {}, t('t-looking')))];
  const parts = [head(mine)];
  if (mine.problem) parts.push(trouble(mine.problem));
  if (!mine.stack) return parts;
  const tabs = [['services', 'd-services'], ['network', 'd-net'], ['data', 'd-data'], ['logs', 'd-logs'], mine.output && ['output', 'd-output']].filter(Boolean);
  parts.push(el('div.seg', { role: 'tablist' }, tabs.map(([id, label]) => el('button', {
    role: 'tab', 'aria-selected': String(mine.view === id), onclick: () => (id === 'logs' ? openLog(mine.log?.of ?? null) : show(id)),
    title: t(label),
  }, t(label), id === 'output' && mine.busy && el('i.spin')))));
  parts.push(mine.copy && copyBar(mine));
  parts.push({ logs: logView, output: outputView, network: networkView, data: dataView }[mine.view]?.(mine) ?? servicesView(mine));
  return parts;
}

function show(view) {
  if (view !== 'logs') forgetLog(page);
  page.view = view;
  draw();
  if (view === 'network') readNetworks(page);
  if (view === 'data') readVolumes(page);
}

const HELP = { 'no-docker': 'd-help-none', 'no-compose': 'd-help-compose', 'docker-off': 'd-help-off', 'docker-denied': 'd-help-denied' };
const FIX = { 'docker-off': 'sudo systemctl start docker', 'docker-denied': 'sudo usermod -aG docker $USER', 'no-compose': 'sudo apt install docker-compose-plugin' };

function trouble(error) {
  const linux = !document.documentElement.classList.contains('framed');
  return el('div.problem', { role: 'alert' }, el('b', {}, errorText(error)),
    HELP[error.code] && el('p', {}, t(HELP[error.code])), linux && FIX[error.code] && el('pre', { dir: 'ltr' }, FIX[error.code]),
    error.code === 'docker-failed' && el('pre', { dir: 'ltr' }, error.detail),
    el('div.acts', {}, button(t('d-again'), () => refresh(), '', false, 'refresh')));
}

function head(mine) {
  const { stack, busy } = mine;
  const all = mine.containers ?? [];
  const on = all.filter(running).length;
  const off = !!busy || !stack;
  const folder = mine.folders?.find(f => f.files.some(one => mine.files.includes(one.path)));
  return el('div.repo', {},
    el('div.title', {}, glyph('docker'), el('div', {}, el('b', {}, mine.loose ? t('d-loose') : ltr(stack?.project ?? folder?.name ?? baseName(mine.path))),
      !mine.loose && el('small', {}, mine.files.map((f, i) => [i > 0 && ' + ', ltr(baseName(f))]).flat())),
    busy ? el('i.spin') : null, tool('refresh', t('d-refresh'), () => refresh()), tool('more', t('d-more'), e => moreMenu(e, mine))),
    picker(mine),
    el('div.pills', {}, stack && el(`span.pill${on ? '.good' : ''}`, {}, t('d-n-on', { on, n: Math.max(all.length, stack.services.filter(s => !s.profiles?.length).length) })),
      el('span.pill', { 'data-sum': 'cpu', hidden: true }), el('span.pill', { 'data-sum': 'memory', hidden: true })),
    !mine.loose && el('div.sync', {},
      button(t('d-up'), () => act('up'), on ? '' : '.main', off, 'play'),
      button(t('d-up-build'), () => act('up-build'), '', off, 'refresh'),
      button(t('d-restart'), () => act('restart'), '', off || !on, 'undo'),
      button(t('d-down'), down, '', off || !all.length, 'stop')),
    stack?.warnings.length > 0 && el('details.warnings', {}, el('summary', {}, t('d-warnings', { n: stack.warnings.length })), el('ul', { dir: 'ltr' }, stack.warnings.map(w => el('li', {}, w)))));
}

/** Which of the files. Several can be used together, such as a general one and one for work. */
function picker(mine) {
  const { folders } = mine;
  const many = folders?.flatMap(f => f.files) ?? [];
  if (mine.loose || many.length < 2) return null;
  const folder = folders.find(f => f.files.some(one => mine.files.includes(one.path)));
  if (!folder) return null;
  const pick = files => {
    if (mine.busy) return;
    mine.files = files;
    mine.project = null;
    settings.dockerFiles = Object.fromEntries([...Object.entries(settings.dockerFiles ?? {}).filter(([k]) => k !== folder.path).slice(-60)]);
    const at = folders.find(f => f.files.some(one => files.includes(one.path)));
    settings.dockerFiles[at.path] = files;
    save();
    reset(mine);
    refresh(mine);
  };
  const base = folder.files.find(f => f.default);
  const extra = base && !mine.files.every(f => f === base.path);
  return el('div.picker', {},
    folders.length > 1 && el('select', { 'aria-label': t('d-folder'), 'data-keep': 'folder', disabled: !!mine.busy, onchange: e => pick([folders[e.target.selectedIndex].files[0].path]) },
      folders.map(f => el('option', { selected: f === folder }, f.path === mine.path ? t('d-this', { name: f.name }) : f.path.startsWith(mine.path) ? f.path.slice(mine.path.length).replace(/^[\\/]/, '') : f.name))),
    folder.files.length > 1 && el('div.chips', {}, folder.files.map(f => el('button.chip', { 'aria-pressed': String(mine.files.at(-1) === f.path), disabled: !!mine.busy, onclick: () => pick([f.path]) }, ltr(f.name)))),
    extra && folder.files.length > 1 && el('label.tick', {}, el('input', { type: 'checkbox', disabled: !!mine.busy, checked: mine.files.includes(base.path), onchange: e => {
      const last = mine.files.at(-1);
      pick(e.target.checked ? [base.path, last] : [last]);
    } }), el('span', {}, t('d-with', { name: `\u2068${base.name}\u2069` }))));
}

/** Another project is on screen from now on. */
function reset(mine) {
  forgetLog(mine);
  Object.assign(mine, { stack: null, containers: null, problem: null, open: null, output: null, view: 'services', networks: null, volumes: null });
  mine.usage.clear();
  mine.details.clear();
  mine.exec.clear();
  draw();
}

function moreMenu(event, mine) {
  const box = event.currentTarget.getBoundingClientRect();
  const off = !!mine.busy || !mine.stack;
  menu(document.documentElement.dir === 'rtl' ? box.right : box.left, box.bottom + 4, [
    ...mine.loose ? [] : [
      { icon: 'gear', label: t('d-build'), run: () => act('build'), off },
      { icon: 'gear', label: t('d-build-clean'), run: () => act('build-clean'), off },
      { icon: 'downloads', label: t('d-pull'), run: () => act('pull'), off },
      null,
      { icon: 'play', label: t('d-start-all'), run: () => act('start'), off },
      { icon: 'stop', label: t('d-stop-all'), run: () => act('stop'), off },
      { icon: 'trash', label: t('d-down-volumes'), run: downVolumes, off },
      null,
      ...mine.files.map(path => ({ icon: 'pencil', label: t('d-open-file', { name: `\u2068${baseName(path)}\u2069` }), run: () => call('open', { path }).catch(showError) })),
    ],
    { icon: 'list', label: t('d-all'), run: showAll },
  ]);
}

/* ---------- buttons ---------- */

/** What these print is the point of them. */
const STAYS = /^(build|pull)/;

/** Runs one command of Compose and shows its own words while it works. */
async function act(name, services = [], quiet = false) {
  const mine = page;
  if (!mine || mine.busy) return;
  return work(mine, `${name}${services.length ? `: ${services.join(' ')}` : ''}`, { stack: stackOf(mine), act: name, services }, quiet);
}

/** The same for one container, also when its files are gone. */
const actOn = (container, name) => page && !page.busy && work(page, `${name}: ${container.name}`, { id: container.id, act: name }, true);

async function work(mine, title, input, quiet) {
  mine.output = { title, lines: [], ended: null };
  mine.busy = title;
  if (!quiet) {
    forgetLog(mine);
    mine.view = 'output';
  }
  draw();
  let run;
  try {
    run = await call('docker_do', input);
  } catch (error) {
    mine.busy = null;
    showError(error);
    return draw();
  }
  mine.output.run = run;
  listen(run, {
    lines: (lines, left) => write(mine.output, lines, left),
    ended: code => {
      const good = code === 0;
      mine.output.ended = { good, code };
      mine.busy = null;
      if (page === mine) {
        // A failure has to be seen, a success speaks for itself.
        if (!good && mine.view === 'services') mine.view = 'output';
        if (good && mine.view === 'output' && !STAYS.test(title)) mine.view = 'services';
        mine.asked = (mine.asked ?? 0) + 1;
        draw();
        refresh(mine);
      }
      if (!good) toast(t('d-act-failed'));
      else if (page !== mine || !inFront(mine.shown) || !quiet) toast(t('d-act-done', { name: `\u2068${title}\u2069` }));
      dockerLook(here?.path);
    },
  });
}

const sure = (title, text, label) => ask({ title, text, buttons: [{ label: t('cancel'), value: false }, { label, value: true, style: 'danger' }] });

async function down() {
  if (await sure(t('d-down-title', { name: page.stack.project }), t('d-down-text'), t('d-down'))) act('down');
}

async function downVolumes() {
  const { volumes, project } = page.stack;
  const text = volumes.length ? t('d-volumes-text', { names: `\u2066${volumes.join(', ')}\u2069` }) : t('d-volumes-none');
  if (await sure(t('d-down-title', { name: project }), text, t('d-volumes-do'))) act('down-volumes');
}

/* ---------- lines that come in ---------- */

const followed = new Map(); // By the number of the run.
let early = []; // Lines can arrive before the answer that names their run.

function listen(run, handler) {
  followed.set(run, handler);
  const waiting = early.filter(e => e.run === run);
  early = early.filter(e => e.run !== run);
  waiting.forEach(dockerEvent);
}

export function dockerEvent(event) {
  const handler = followed.get(event.run);
  if (!handler) {
    early = [...early, event].slice(-50);
    return;
  }
  if (event.lines) return handler.lines(event.lines, event.left_out);
  if (event.stage) return handler.stage(event.stage, event.done);
  followed.delete(event.run);
  handler.ended(event.ended.code, event.ended);
}

const lineNode = ([bad, text]) => el(`div${/\b(error|fatal|panic|exception|critical)\b/i.test(text) ? '.bad' : /\bwarn(ing)?\b/i.test(text) ? '.watch' : ''}${bad ? '.err' : ''}`, {}, text || '\u200b');

/** Adds lines to a list, and to the screen when that is where one is looking. */
function write(target, lines, left = 0) {
  if (left) lines = [[true, t('d-left-out', { n: left })], ...lines];
  target.lines.push(...lines);
  if (target.lines.length > MOST_LINES) target.lines.splice(0, target.lines.length - MOST_LINES);
  const { pre } = target;
  if (!pre?.isConnected || target.paused) return;
  const end = pre.scrollHeight - pre.scrollTop - pre.clientHeight < 40;
  const fits = fitting(target);
  pre.append(...lines.filter(fits).map(lineNode));
  while (pre.childElementCount > MOST_LINES) pre.firstElementChild.remove();
  if (end) pre.scrollTop = pre.scrollHeight;
}

const fitting = target => {
  const wanted = target.filter?.trim().toLowerCase();
  return wanted ? ([, text]) => text.toLowerCase().includes(wanted) : () => true;
};

function linesBox(target) {
  target.pre = el('pre.lines', { dir: 'ltr', tabIndex: 0, 'aria-label': t('d-output') }, target.lines.filter(fitting(target)).map(lineNode));
  target.pre.classList.toggle('wrap', settings.dockerWrap !== false);
  requestAnimationFrame(() => { target.pre.scrollTop = target.pre.scrollHeight; });
  return target.pre;
}

const copyLines = async target => {
  await navigator.clipboard.writeText(target.lines.filter(fitting(target)).map(([, text]) => text).join('\n')).then(() => toast(t('d-copied')), () => showError({ code: 'other' }));
};

function outputView(mine) {
  const { output } = mine;
  return [
    el('div.log-bar', {}, el('b', {}, ltr(output.title)), output.ended
      ? el(`span.pill.${output.ended.good ? 'good' : 'behind'}`, {}, t(output.ended.good ? 'd-ended-good' : 'd-ended-bad'))
      : button(t('d-cancel'), () => call('docker_stop', { run: output.run }).catch(showError), '', !output.run),
    tool('twins', t('d-copy'), () => copyLines(output))),
    linesBox(output),
  ];
}

/* ---------- logs ---------- */

function forgetLog(mine) {
  const { log } = mine;
  if (!log) return;
  mine.log = null;
  followed.delete(log.run);
  if (log.run) call('docker_stop', { run: log.run }).catch(() => {});
}

/** `of` is a container, or null for the whole project. */
async function openLog(of) {
  const mine = page;
  const filter = mine.log?.filter ?? '';
  forgetLog(mine);
  if (!of && mine.loose) of = mine.containers[0];
  const log = mine.log = { of, lines: [], filter };
  mine.view = 'logs';
  draw();
  if (!of && !mine.containers.length) return;
  try {
    const run = await call('docker_logs', { ...of ? { id: of.id } : { stack: stackOf(mine) }, tail: 500, times: !!settings.dockerTimes });
    log.run = run;
    // Closed or changed while it started.
    if (mine.log !== log) return call('docker_stop', { run }).catch(() => {});
    listen(run, { lines: (lines, left) => write(log, lines, left), ended: () => { log.ended = true; } });
  } catch (error) {
    if (mine.log === log) write(log, [[true, error.detail || errorText(error)]]);
  }
}

function logView(mine) {
  const { log } = mine;
  if (!mine.containers.length) return [el('p.dim', {}, t('d-no-containers'))];
  const again = () => openLog(log.of);
  const redo = () => log.pre.replaceChildren(...log.lines.filter(fitting(log)).map(lineNode));
  const pause = tool('pause', t('d-pause'), () => {
    log.paused = !log.paused;
    pause.classList.toggle('on', log.paused);
    pause.setAttribute('aria-pressed', String(log.paused));
    if (!log.paused) { redo(); log.pre.scrollTop = log.pre.scrollHeight; }
  });
  const flag = (key, label, run) => el('label.tick', {}, el('input', { type: 'checkbox', checked: key === 'dockerWrap' ? settings[key] !== false : !!settings[key], onchange: e => { settings[key] = e.target.checked; save(); run(); } }), el('span', {}, t(label)));
  const choice = el('select', { 'aria-label': t('d-logs-of'), onchange: () => openLog(mine.containers.find(c => c.id === choice.value) ?? null) },
    !mine.loose && el('option', { value: '', selected: !log.of }, t('d-logs-all')),
    mine.containers.map(c => el('option', { value: c.id, selected: log.of?.id === c.id }, c.service ?? c.name)));
  const filter = el('input', { type: 'text', dir: 'auto', value: log.filter, placeholder: t('d-filter'), 'aria-label': t('d-filter'), oninput: () => { log.filter = filter.value; redo(); log.pre.scrollTop = log.pre.scrollHeight; } });
  log.box = el('div.log-box', {},
    el('div.log-bar', {}, choice, filter, pause, tool('twins', t('d-copy'), () => copyLines(log)), tool('broom', t('d-clear'), () => { log.lines.length = 0; redo(); })),
    el('div.log-flags', {}, flag('dockerTimes', 'd-times', again), flag('dockerWrap', 'd-wrap', () => log.pre.classList.toggle('wrap', settings.dockerWrap))),
    linesBox(log));
  return [log.box];
}

/* ---------- services and containers ---------- */

function servicesView(mine) {
  const { stack, containers } = mine;
  const of = name => containers.filter(c => c.service === name);
  const known = new Set(stack.services.map(s => s.name));
  const rest = containers.filter(c => !known.has(c.service));
  const services = stack.services.map(service => {
    const own = of(service.name);
    return own.length ? own.map(c => containerRow(mine, c, service, own.length > 1)) : serviceRow(mine, service);
  });
  return [
    services,
    rest.length > 0 && [!mine.loose && el('h4', {}, t('d-other')), rest.map(c => containerRow(mine, c, null, true))],
    !stack.services.length && !rest.length && el('p.dim', {}, t('d-no-containers')),
  ];
}

/** A service that has no container yet. */
function serviceRow(mine, service) {
  return el('div.service', {},
    el('div.line', {}, el('i.state.off'), el('div.name', {}, el('b', {}, ltr(service.name)),
      el('small', {}, t(service.profiles?.length ? 'd-optional' : 'd-not-made'), ' · ', ltr(service.image ?? t('d-own-image')))),
    tool('play', t('d-up-one', { name: service.name }), () => act('up', [service.name], true), !!mine.busy)));
}

function stateOf(c) {
  const since = c.since ? roughly((Date.now() - Date.parse(c.since)) / 1000) : '';
  if (c.state === 'running') {
    if (c.health === 'unhealthy') return { kind: 'bad', text: t('d-unhealthy', { since }) };
    if (c.health === 'starting') return { kind: 'watch', text: t('d-starting', { since }) };
    return { kind: 'ok', text: t(c.health === 'healthy' ? 'd-healthy' : 'd-running', { since }) };
  }
  if (c.state === 'restarting') return { kind: 'bad', text: t('d-restarting', { code: c.exit }) };
  if (c.state === 'paused') return { kind: 'watch', text: t('d-paused') };
  if (c.state === 'created') return { kind: 'off', text: t('d-created') };
  if (c.memory_ran_out) return { kind: 'bad', text: t('d-memory-out', { since }) };
  // 130, 137 and 143: somebody stopped it.
  const stopped = [0, 130, 137, 143].includes(c.exit);
  return { kind: stopped ? 'off' : 'bad', text: t(stopped ? 'd-stopped' : 'd-crashed', { since, code: c.exit }) };
}

function containerRow(mine, c, service, several) {
  const on = running(c);
  const { kind, text } = stateOf(c);
  const open = mine.open === c.id;
  const off = !!mine.busy;
  const label = several || !c.service ? c.name : c.service;
  const flip = () => {
    mine.open = open ? null : c.id;
    draw();
    if (!open) detail(mine, c);
  };
  const usage = on && el('div.usage', {},
    ...['cpu', 'memory'].map(key => el('div', { title: t(`d-${key}`) }, el('small', {}, t(`d-${key}-short`)), el('div.use', {}, el('i')), el('span', {}, '…'))));
  if (usage) mine.nodes.set(c.id, { usage });
  const web = c.ports.filter(p => p.host && p.kind === 'tcp');
  return el(`div.service${open ? '.on' : ''}`, { 'data-name': c.name },
    el('div.line', {}, el(`i.state.${kind}`),
      el('button.name', { 'aria-expanded': String(open), title: c.name, onclick: flip }, el('b', {}, ltr(label)), el('small', {}, text, c.restarts > 0 && ` · ${t('d-restarts', { n: c.restarts })}`)),
      c.state === 'paused' ? tool('play', t('d-unpause'), () => actOn(c, 'unpause'), off)
        : on ? tool('stop', t('d-stop'), () => actOn(c, 'stop'), off) : tool('play', t('d-start'), () => actOn(c, 'start'), off),
      on && tool('undo', t('d-restart'), () => actOn(c, 'restart'), off),
      tool('list', t('d-logs'), () => openLog(c)),
      on && tool('terminal', t('d-shell'), () => call('docker_shell', { id: c.id }).catch(showError)),
      tool('more', t('d-more'), e => containerMenu(e, c, service))),
    web.length > 0 && el('div.ports', {}, web.map(p => portLink(p, on))),
    usage,
    open && detailBox(mine, c));
}

function containerMenu(event, c, service) {
  const box = event.currentTarget.getBoundingClientRect();
  const off = !!page.busy;
  const on = running(c);
  menu(document.documentElement.dir === 'rtl' ? box.right : box.left, box.bottom + 4, [
    service && { icon: 'refresh', label: t('d-recreate'), run: () => act('recreate', [service.name]), off },
    service?.build && { icon: 'gear', label: t('d-rebuild-one'), run: () => act('up-build', [service.name]), off },
    service?.image && !service.build && { icon: 'downloads', label: t('d-pull'), run: () => act('pull', [service.name]), off },
    service && null,
    { icon: 'twins', label: t('d-copy-id'), run: () => navigator.clipboard.writeText(c.id.slice(0, 12)).then(() => toast(t('d-copied')), showError) },
    on && c.state !== 'paused' && { icon: 'pause', label: t('d-pause-one'), run: () => actOn(c, 'pause'), off },
    on && { icon: 'close', label: t('d-kill'), run: () => actOn(c, 'kill'), off },
    !on && { icon: 'trash', label: t('d-remove'), off, run: async () => {
      if (await sure(t('d-remove-title', { name: c.name }), t('d-remove-text'), t('d-remove'))) actOn(c, 'remove');
    } },
  ].filter(entry => entry === null || entry));
}

/** Numbers change every few seconds. Only they are written, so nothing jumps. */
function showUsage(mine) {
  const [cpu, memory] = [...mine.usage.values()].reduce(([c, m], now) => [c + now.cpu, m + now.memory], [0, 0]);
  for (const [id, { usage }] of mine.nodes) {
    const now = mine.usage.get(id);
    if (!now) continue;
    const parts = usage.children;
    const fill = (box, part, text) => {
      box.querySelector('i').style.width = `${Math.min(100, Math.max(0, part * 100))}%`;
      box.querySelector('.use').className = `use${part > 0.9 ? ' full' : part > 0.7 ? ' much' : ''}`;
      box.querySelector('span').textContent = text;
    };
    fill(parts[0], now.cpu / 100, percent(now.cpu));
    fill(parts[1], now.limit ? now.memory / now.limit : 0, size(now.memory));
    const live = mine.body.querySelector('.live');
    if (live?.dataset.id === id) live.replaceChildren(...liveView(now));
  }
  const sum = (key, text) => {
    const node = mine.body.querySelector(`[data-sum=${key}]`);
    if (!node) return;
    node.hidden = !mine.usage.size;
    node.textContent = `${t(`d-${key}-short`)} ${text}`;
  };
  sum('cpu', percent(cpu));
  sum('memory', size(memory));
}

const percent = n => t('d-percent', { n: Math.round(n * 10) / 10 });

/** The processor over the last minute or two, and what went through the network. */
function liveView(now) {
  const most = Math.max(10, ...now.past);
  const bars = el('div.past', { role: 'img', 'aria-label': `${t('d-cpu')}: ${percent(now.cpu)}` }, now.past.map(value => {
    const bar = el('i');
    bar.style.height = `${Math.max(3, value / most * 100)}%`;
    return bar;
  }));
  const pair = (label, a, b) => el('div', {}, el('small', {}, t(label)), el('span', {}, `↓ ${size(a)}  ↑ ${size(b)}`));
  return [bars, el('div.flow', {}, pair('d-net', now.received, now.sent), pair('d-disk', now.read, now.written),
    el('div', {}, el('small', {}, t('d-tasks')), el('span', {}, num(now.tasks))))];
}

async function detail(mine, c) {
  const found = await call('docker_details', { id: c.id }).catch(error => ({ error }));
  if (page !== mine) return;
  mine.details.set(c.id, found);
  if (mine.open === c.id) draw();
}

function detailBox(mine, c) {
  const more = mine.details.get(c.id);
  const fact = (label, value) => value && el('tr', {}, el('th', {}, t(label)), el('td', {}, value));
  const limits = more && [more.cpu_limit && t('d-limit-cpu', { n: more.cpu_limit }), more.memory_limit > 0 && size(more.memory_limit)].filter(Boolean).join(' · ');
  const now = mine.usage.get(c.id);
  return el('div.detail', {},
    running(c) && el('div.live', { 'data-id': c.id }, now && liveView(now)),
    c.error && el('div.problem', {}, el('pre', { dir: 'ltr' }, c.error)),
    el('table', {}, el('tbody', {},
      fact('d-image', ltr(c.image)), fact('d-command', c.command && ltr(c.command)),
      fact('d-ports', c.ports.length > 0 && c.ports.map(p => el('div', {}, ltr(p.host ? `${p.host} → ${p.inside}/${p.kind}` : `${p.inside}/${p.kind}`), !p.host && ` (${t('d-inside-only')})`))),
      fact('d-networks', c.networks.length > 0 && c.networks.map(n => el('div', {}, ltr(`${n.name}${n.ip ? `  ${n.ip}` : ''}`)))),
      fact('d-policy', more?.policy && more.policy !== 'no' && ltr(more.policy)), fact('d-limits', limits), fact('d-made', more?.created && date(Date.parse(more.created))))),
    c.mounts.length > 0 && [el('h4', {}, t('d-data')), c.mounts.map(m => el('div.mount', {}, glyph(m.kind === 'volume' ? 'disk' : 'plus'),
      el('div', {}, ltr(m.to), el('small', {}, t(m.kind === 'volume' ? 'd-volume' : m.kind === 'bind' ? 'd-bind' : 'd-tmpfs'), ' ', ltr(m.kind === 'volume' ? m.name : m.from), !m.writes && ` (${t('d-read-only')})`)),
      m.path && el('button.link', { onclick: () => actions.go(m.path) }, t('t-show'))))],
    more?.processes?.length > 0 && el('details', {}, el('summary', {}, `${t('d-processes')} (${num(more.processes.length)})`),
      el('div.scroll-x', {}, el('table.processes', { dir: 'ltr' }, el('tbody', {}, more.processes.map(p => el('tr', {}, el('td', {}, p.pid), el('td', {}, `${p.cpu}%`), el('td', {}, size(p.memory)), el('td', {}, p.command))))))),
    more?.env?.length > 0 && envBox(more.env),
    running(c) && execBox(mine, c),
    !more && el('i.spin'));
}

/** Passwords often stand here, so each value is shown only when it is asked for. */
const envBox = env => el('details.env', {}, el('summary', {}, `${t('d-env')} (${num(env.length)})`),
  env.map(([name, value]) => {
    const shown = el('button.link', { title: t('d-reveal'), 'aria-label': `${t('d-reveal')} ${name}`, onclick: () => shown.replaceWith(el('code', { dir: 'ltr' }, value || '""')) }, '••••••');
    return el('div', {}, el('code', { dir: 'ltr' }, name), shown);
  }));

/** One command inside the container, without leaving the page. */
function execBox(mine, c) {
  const done = mine.exec.get(c.id);
  const go = async () => {
    const command = field.value.trim();
    if (!command || mine.exec.get(c.id)?.running) return;
    const result = { command, lines: [], running: true };
    mine.exec.set(c.id, result);
    draw();
    try {
      result.run = await call('docker_exec', { id: c.id, command });
    } catch (error) {
      result.running = false;
      write(result, [[true, error.detail || errorText(error)]]);
      return draw();
    }
    listen(result.run, { lines: (lines, left) => write(result, lines, left), ended: code => {
      result.running = false;
      if (code) write(result, [[true, t('d-exit', { code })]]);
      else if (!result.lines.length) write(result, [[false, t('d-silent')]]);
      if (page === mine) draw();
    } });
  };
  const field = el('input', { type: 'text', dir: 'ltr', spellcheck: false, placeholder: 'ls -la', 'aria-label': t('d-exec'), 'data-keep': 'command', value: mine.command,
    oninput: () => { mine.command = field.value; }, onkeydown: e => e.key === 'Enter' && go() });
  return [
    el('h4', {}, t('d-exec')),
    el('div.adder', {}, field, done?.running ? button(t('d-cancel'), () => call('docker_stop', { run: done.run }).catch(showError)) : button(t('d-exec-run'), go)),
    done && linesBox(done),
  ];
}

const portLink = (p, on) => el('button.link', { title: t('d-open-port'), disabled: !on, onclick: () => call('docker_port', { port: p.host }).catch(showError) }, ltr(`localhost:${p.host}`));

/* ---------- networks and ports ---------- */

async function readNetworks(mine) {
  const names = [...new Set(mine.containers.flatMap(c => c.networks.map(n => n.name)))].filter(n => !['host', 'none'].includes(n));
  const found = await call('docker_networks', { ids: names }).catch(() => []);
  if (page !== mine) return;
  mine.networks = found;
  if (mine.view === 'network') draw();
}

const labelOf = c => c.service ?? c.name;

/** What can be reached from outside, and who talks to whom inside. */
function networkView(mine) {
  const { containers, stack } = mine;
  if (!containers.length) return el('p.dim', {}, t('d-no-containers'));
  const doors = containers.flatMap(c => c.ports.filter(p => p.host).map(p => ({ c, p }))).sort((a, b) => a.p.host - b.p.host);
  const needs = new Map(stack.services.map(s => [s.name, s.needs ?? []]));
  const names = [...new Set(containers.flatMap(c => c.networks.map(n => n.name)))].sort();
  const node = (c, ip) => el('div.node', { title: c.name }, el(`i.state.${stateOf(c).kind}`), el('div', {}, el('b', {}, ltr(labelOf(c))), ip && el('small', {}, ltr(ip)),
    needs.get(c.service)?.length > 0 && el('small', {}, t('d-needs'), ' ', ltr(needs.get(c.service).join(', ')))));
  return [
    el('h4', {}, t('d-doors')),
    doors.length ? el('div.doors', {}, doors.map(({ c, p }) => el('div.door', {},
      el('div.end', {}, p.kind === 'tcp' ? portLink(p, running(c)) : ltr(`${p.host}/${p.kind}`), el(`small${p.open ? '.open' : ''}`, { title: t(p.open ? 'd-open-text' : 'd-closed-text') }, t(p.open ? 'd-open' : 'd-closed'))),
      el('i.arrow'), el('div.end', {}, el('b', {}, ltr(labelOf(c))), el('small', {}, ltr(`:${p.inside}`)))))) : el('p.dim', {}, t('d-no-doors')),
    names.map(name => {
      const about = mine.networks?.find(n => n.name === name);
      return el('div.network', {},
        el('div.net-head', {}, glyph('net'), el('div', {}, el('b', {}, ltr(about?.short ?? name)), el('small', {}, ltr([about?.driver, about?.subnet].filter(Boolean).join('  ')))),
          about?.internal && el('span.pill', { title: t('d-internal-text') }, t('d-internal'))),
        el('div.nodes', {}, containers.filter(c => c.networks.some(n => n.name === name)).map(c => node(c, c.networks.find(n => n.name === name).ip))));
    }),
    el('p.dim.net-hint', {}, t('d-net-hint')),
  ];
}

/* ---------- volumes and folders ---------- */

async function readVolumes(mine) {
  const names = mine.view === 'all' ? [] : [...new Set([...mine.stack.volumes, ...mine.containers.flatMap(c => c.mounts.filter(m => m.kind === 'volume').map(m => m.name))])];
  try {
    const found = names.length || mine.view === 'all' ? await call('docker_volumes', { ids: names }) : [];
    if (page !== mine) return;
    mine.volumes = found;
  } catch (error) {
    if (page !== mine) return;
    mine.volumes = [];
    showError(error);
  }
  if (['all', 'data'].includes(mine.view)) draw();
  if (mine.view === 'data') sizeUp(mine);
}

/** Sizes that a running container can tell quickly. */
async function sizeUp(mine) {
  for (const v of mine.volumes) {
    if (mine.sizes.has(v.name)) continue;
    const user = mine.containers.find(c => c.state === 'running' && c.mounts.some(m => m.name === v.name));
    if (!user) continue;
    mine.sizes.set(v.name, null);
    const found = await call('docker_volume_size', { id: user.id, folder: user.mounts.find(m => m.name === v.name).to }).catch(() => null);
    if (page !== mine) return;
    if (found != null) mine.sizes.set(v.name, found);
    if (mine.view === 'data') draw();
  }
}

/** All sizes, from Docker itself. That can take minutes. */
async function sizeAll() {
  const mine = page;
  mine.sizing = true;
  draw();
  try {
    for (const [name, bytes] of Object.entries(await call('docker_volume_sizes'))) if (bytes != null) mine.sizes.set(name, bytes);
  } catch (error) {
    showError(error);
  }
  mine.sizing = false;
  if (page === mine) draw();
}

const measureButton = mine => el('div.acts.start', {}, mine.sizing ? el('span.dim', {}, el('i.spin'), ' ', t('d-sizing')) : button(t('d-size-all'), sizeAll, '', false, 'space'));

function dataView(mine) {
  if (!mine.volumes) return el('div.wait', {}, el('i.spin'), el('b', {}, t('t-looking')));
  const missing = mine.stack.volumes.filter(name => !mine.volumes.some(v => v.name === name));
  const folders = new Map();
  for (const c of mine.containers) {
    for (const m of c.mounts.filter(one => one.kind === 'bind')) folders.set(m.from, [...folders.get(m.from) ?? [], { c, m }]);
  }
  return [
    el('p.dim', {}, t('d-data-text')),
    mine.volumes.map(v => volumeCard(mine, v)),
    missing.length > 0 && el('p.dim', {}, t('d-volumes-later'), ' ', ltr(missing.join(', '))),
    !mine.volumes.length && !missing.length && el('p.dim', {}, t('d-no-volumes')),
    mine.volumes.some(v => mine.sizes.get(v.name) == null) && measureButton(mine),
    folders.size > 0 && [el('h4', {}, t('d-folders')), el('p.dim', {}, t('d-folders-text')), [...folders].map(([from, uses]) => el('div.mount', {}, glyph('plus'),
      el('div', {}, ltr(from), uses.map(({ c, m }) => el('small', {}, ltr(`${labelOf(c)} → ${m.to}`), !m.writes && ` (${t('d-read-only')})`))),
      uses[0].m.path && el('button.link', { onclick: () => actions.show(uses[0].m.path) }, t('t-show'))))],
  ];
}

function volumeCard(mine, v) {
  const bytes = mine.sizes.get(v.name);
  const most = Math.max(1, ...mine.volumes.map(one => mine.sizes.get(one.name) ?? 0));
  const bar = bytes != null && el('div.use', {}, el('i'));
  if (bar) bar.firstElementChild.style.width = `${Math.max(1, bytes / most * 100)}%`;
  const off = !!mine.busy;
  const uses = v.used.map(user => {
    const c = mine.containers?.find(one => one.name === user.name);
    return el('span.user', {}, el(`i.state.${user.on ? 'ok' : 'off'}`), ltr([c ? labelOf(c) : user.name, c?.mounts.find(m => m.name === v.name)?.to].filter(Boolean).join(' → ')));
  });
  return el('div.volume-card', { 'data-volume': v.name },
    el('div.net-head', {}, glyph('volume'), el('div', {}, el('b', {}, v.unnamed ? t('d-unnamed') : ltr(mine.view === 'all' ? v.name : v.short ?? v.name)), el('small', { title: v.name }, ltr(v.unnamed ? v.name.slice(0, 12) : v.name))),
      el('span.size', {}, bytes != null ? size(bytes) : '')),
    bar,
    el('div.users', {}, uses.length ? uses : el('span.dim', {}, t('d-unused'))),
    el('div.acts.start', {}, button(t('d-save'), () => saveVolume(v), '', off, 'backup'), button(t('d-back'), () => backVolume(v), '', off, 'undo'),
      tool('trash', t(v.used.length ? 'd-in-use' : 'd-volume-remove'), () => removeVolume(v), off || v.used.length > 0)));
}

const stamp = () => {
  const now = new Date();
  const two = n => String(n).padStart(2, '0');
  return `${now.getFullYear()}-${two(now.getMonth() + 1)}-${two(now.getDate())}-${two(now.getHours())}${two(now.getMinutes())}${two(now.getSeconds())}`;
};
const quoted = v => `\u2066${v.short ?? (v.unnamed ? v.name.slice(0, 12) : v.name)}\u2069`;

async function saveVolume(v) {
  const found = await choose({ title: t('d-save-title', { name: quoted(v) }), start: settings.dockerCopies ?? actions.home() });
  if (!found) return;
  settings.dockerCopies = found.path;
  save();
  const on = v.used.filter(u => u.on).map(u => u.name);
  const rest = on.length ? await ask({ title: t('d-rest-title'), text: t('d-rest-text', { names: `\u2066${on.join(', ')}\u2069` }),
    buttons: [{ label: t('cancel'), value: null }, { label: t('d-rest-no'), value: false }, { label: t('d-rest-yes'), value: true, style: 'main' }] }) : false;
  if (rest == null) return;
  copy('docker_volume_save', { volume: v.name, folder: found.path, stamp: stamp(), rest }, quoted(v), result => t('d-saved', { name: quoted(v), size: size(result.size) }));
}

async function backVolume(v) {
  const found = await choose({ title: t('d-back-title', { name: quoted(v) }), start: settings.dockerCopies ?? actions.home(), files: true });
  if (!found) return;
  if (found.dir) return toast(t('d-back-file'));
  const on = v.used.filter(u => u.on).map(u => u.name);
  const text = `${t('d-back-text', { file: `\u2066${baseName(found.path)}\u2069` })}${on.length ? ` ${t('d-back-rest', { names: `\u2066${on.join(', ')}\u2069` })}` : ''}`;
  if (!await sure(t('d-back-sure', { name: quoted(v) }), text, t('d-back-do'))) return;
  copy('docker_volume_back', { volume: v.name, file: found.path, stamp: stamp() }, quoted(v), () => t('d-back-done', { name: quoted(v) }));
}

async function removeVolume(v) {
  if (!await sure(t('d-volume-title', { name: quoted(v) }), t('d-volume-text'), t('d-volume-remove'))) return;
  const mine = page;
  await call('docker_volume_remove', { volume: v.name }).catch(showError);
  if (page === mine) readVolumes(mine);
}

/** One copy at a time. It goes on while one looks at other pages. */
async function copy(command, input, name, words) {
  const mine = page;
  if (mine.busy) return;
  mine.busy = command;
  const now = mine.copy = { name, stage: 'rest', done: 0 };
  draw();
  const end = (error, result) => {
    mine.busy = null;
    mine.copy = null;
    mine.sizes.delete(input.volume);
    if (page === mine) {
      draw();
      if (mine.view === 'all' || mine.view === 'data') readVolumes(mine);
      if (mine.stack) look(mine).catch(() => {});
    }
    if (error) return error.code === 'cancelled' ? toast(t('d-copy-cancelled')) : showError(error);
    if (result.asleep) showError(result.asleep);
    toast(words(result), { label: t('t-show'), stay: 15000, run: () => actions.show(result.path) });
  };
  try {
    now.run = await call(command, input);
  } catch (error) {
    return end(error);
  }
  listen(now.run, {
    lines() {},
    stage: (stage, done) => { [now.stage, now.done] = [stage, done]; drawCopy(mine); },
    ended: (code, { result, error }) => end(error, result),
  });
  drawCopy(mine);
}

function copyBar(mine) {
  const { copy: now } = mine;
  const last = ['back', 'undo'].includes(now.stage);
  return el('div.copy-bar', { role: 'status' }, el('i.spin'), el('div', {}, el('b', {}, t(`d-stage-${now.stage}`, { name: now.name })), el('small', {}, now.done ? size(now.done) : '')),
    button(t('d-cancel'), () => call('docker_stop', { run: now.run }).catch(showError), '', !now.run || last));
}

const drawCopy = mine => {
  const bar = mine.body.querySelector('.copy-bar');
  if (page === mine && mine.copy) bar?.replaceWith(copyBar(mine));
};

/* ---------- everything on this computer ---------- */

async function showAll() {
  const mine = page;
  forgetLog(mine);
  mine.view = 'all';
  mine.allView = 'projects';
  mine.all = null;
  mine.problem = null;
  draw();
  try {
    mine.all = await call('docker_all');
  } catch (error) {
    mine.problem = error;
  }
  if (page === mine && mine.view === 'all') draw();
}

function allView(mine) {
  const none = mine.folders?.length === 0;
  const parts = [
    none && el('div.none', {}, glyph('docker'), el('b', {}, t('d-none')), el('p', {}, t('d-none-text'))),
    el('div.rules-head', {}, el('h4', {}, t('d-all')), !none && el('button.link', { onclick: () => { show('services'); if (!mine.stack) refresh(mine); } }, t('back'))),
  ];
  if (mine.problem) return [...parts, HELP[mine.problem.code] ? trouble(mine.problem) : el('div.problem', {}, el('b', {}, errorText(mine.problem)), el('pre', { dir: 'ltr' }, mine.problem.detail))];
  if (!mine.all) return [...parts, el('div.wait', {}, el('i.spin'), el('b', {}, t('t-looking')))];
  const { projects, loose, loose_on: looseOn } = mine.all;
  parts.push(el('div.seg', { role: 'tablist' }, [['projects', 'd-projects'], ['volumes', 'd-volumes-all']].map(([id, label]) => el('button', { role: 'tab', 'aria-selected': String((mine.allView ?? 'projects') === id), onclick: () => {
    mine.allView = id;
    mine.volumes = null;
    draw();
    if (id === 'volumes') readVolumes(mine);
  } }, t(label)))), mine.copy && copyBar(mine));
  if (mine.allView === 'volumes') {
    if (!mine.volumes) return [...parts, el('div.wait', {}, el('i.spin'), el('b', {}, t('t-looking')))];
    return [...parts, measureButton(mine), mine.volumes.map(v => volumeCard(mine, v)), !mine.volumes.length && el('p.dim', {}, t('d-no-volumes'))];
  }
  const open = (files, project, isLoose = false) => {
    if (mine.busy) return toast(t('d-busy'));
    Object.assign(mine, { files, project, loose: isLoose, folders: mine.folders ?? [], volumes: null });
    reset(mine);
    refresh(mine);
    tick(mine);
  };
  const row = (name, on, count, run, folder) => el('div.service', {}, el('div.line', {}, el(`i.state.${on === count ? 'ok' : on ? 'watch' : 'off'}`),
    el('button.name', { onclick: run, disabled: !run }, el('b', {}, name), el('small', {}, t('d-n-on', { on, n: count }), folder && [' · ', ltr(folder)])),
    folder && tool('home', t('t-show'), () => actions.go(folder))));
  return [...parts,
    projects.map(p => row(ltr(p.name), p.on, p.count, p.there ? () => open(p.files, p.name) : null, p.there && p.path)),
    loose > 0 && row(t('d-loose'), looseOn, loose, () => open([], null, true)),
    !projects.length && !loose && el('p.dim', {}, t('d-no-containers'))];
}
