import { el } from './dom.js';
import { call } from './backend.js';
import { glyph } from './icons.js';
import { t, num, date, errorText } from './i18n.js';
import { ask, menu, showError, toast } from './dialogs.js';
import { closePage, openPage, reveal } from './panel.js';
import { baseName, parentOf } from './paths.js';

/* Git, beside the files: what changed, what was not sent yet, history, branches. */
let settings = {};
let save = () => {};
let actions = { redraw() {}, changed() {}, show() {} };
let here = null; // The project of the folder on screen: { top, state?, marks? }
let newest = 0;
let page = null; // { top, body, shown, view, state, message, open, busy, problem }

export function startGit(kept, keep, next) {
  [settings, save, actions] = [kept, keep, next];
}

const trusted = top => (settings.trusted ?? []).includes(top);

async function git(name, top, input = {}) {
  const send = () => call(`git_${name}`, { path: top, trusted: trusted(top), ...input });
  const result = await send();
  if (!result?.ask) return result;
  const yes = await ask({ title: t('g-trust-title', { name: baseName(result.top) }), text: t('g-trust-text'),
    buttons: [{ label: t('cancel'), value: false }, { label: t('g-trust'), value: true, style: 'main' }] });
  if (!yes) return null;
  settings.trusted = [...(settings.trusted ?? []), result.top].slice(-200);
  save();
  return send();
}

/* ---------- the folder on screen ---------- */

/** Asks quietly about the folder on screen: no questions, no errors. */
export async function gitLook(path) {
  const id = ++newest;
  if (settings.git === false) return setHere(null);
  const project = path && await call('git_top', { path }).catch(() => null);
  if (id !== newest) return;
  if (!project || !settings.git) return setHere(project ? { top: project.top } : null);
  const state = await call('git_state', { path: project.top, trusted: trusted(project.top) }).catch(() => null);
  if (id !== newest) return;
  setHere({ top: project.top, state: state && !state.ask ? state : null });
}

function setHere(next) {
  if (JSON.stringify(next?.state) === JSON.stringify(here?.state) && next?.top === here?.top) return;
  here = next;
  if (here?.state) {
    here.marks = new Map();
    for (const file of here.state.files) {
      here.marks.set(file.at, file);
      for (let dir = parentOf(file.at); dir.length > here.top.length && !here.marks.has(dir); dir = parentOf(dir)) here.marks.set(dir, null);
    }
    if (page && page.top === here.top && !page.busy) {
      page.state = here.state;
      if (page.view === 'changes') draw();
    }
  }
  actions.redraw();
}

const letterOf = file => (file.conflict ? '!' : file.unstaged === '?' ? '+' : file.unstaged !== '.' ? file.unstaged : file.staged);
const KINDS = { '!': 'conflict', '+': 'new', A: 'new', M: 'edited', T: 'edited', D: 'gone', R: 'moved', C: 'moved' };
const kindOf = letter => KINDS[letter] ?? 'edited';

/** The mark on a file or folder inside the project. */
export function gitMark(item) {
  if (!here?.marks?.has(item.path)) return null;
  const file = here.marks.get(item.path);
  if (!file) return { kind: 'changed', title: t('g-inside') };
  const letter = letterOf(file);
  return { kind: `letter.${kindOf(letter)}`, text: letter, title: t(`g-${kindOf(letter)}`) };
}

/** For the status bar: the branch, and what still has to be sent. */
export function gitChip() {
  if (!here) return null;
  const { top, state } = here;
  if (!settings.git || !state) {
    return el('button.git-chip.quiet', { title: t('g-on-text'), onclick: () => openGit(top) }, glyph('branch'), t(settings.git ? 'git' : 'g-on'));
  }
  return el('button.git-chip', { title: t('git'), onclick: () => openGit(top) }, glyph('branch'), el('bdi', {}, nameOf(state)), ...pills(state, true));
}

const nameOf = state => (state.detached ? t('g-detached') : state.branch);
const pill = (kind, text, title) => el(`span.pill.${kind}`, { title }, text);

function pills(state, withFiles) {
  const count = state.files.length + state.more;
  return [
    withFiles && count > 0 && pill('changed', t('g-n-changed', { n: count })),
    state.ahead > 0 && pill('ahead', t('g-n-ahead', { n: state.ahead })),
    state.behind > 0 && pill('behind', t('g-n-behind', { n: state.behind })),
    !state.detached && !state.fresh && !state.upstream && pill('ahead', t('g-never')),
  ].filter(Boolean);
}

/* ---------- the page ---------- */

const button = (label, run, style = '', off = false, icon) => el(`button.btn${style}`, { onclick: run, disabled: off }, icon && glyph(icon), el('span', {}, label));
const tool = (icon, label, run) => el('button.tool', { title: t(label), 'aria-label': t(label), onclick: run }, glyph(icon));

/** Opening it once also turns the marks on. */
export async function openGit(path) {
  if (!settings.git) {
    settings.git = true;
    save();
  }
  let project;
  try {
    project = await call('git_top', { path });
  } catch (error) {
    return showError(error);
  }
  const top = project?.top ?? null;
  if (page && page.top === top && top) {
    reveal(page.shown);
    return reload();
  }
  const mine = { top, path, view: 'changes', body: el('div.health.git'), message: '', open: null, read: new Set() };
  mine.shown = openPage('git', t('git'), mine.body, () => { if (page === mine) page = null; });
  page = mine;
  if (!top) return drawNone();
  await reload();
  gitLook(path);
}

export function toggleGit(path) {
  settings.git = settings.git === false;
  save();
  if (!settings.git && page) closePage(page.shown);
  gitLook(path);
}

function drawNone() {
  const make = async () => {
    const { path } = page;
    try {
      if (!await git('init', path)) return;
    } catch (error) {
      return showError(error);
    }
    closePage(page.shown);
    openGit(path);
  };
  page.body.replaceChildren(el('div.wait', {}, glyph('branch'), el('b', {}, t('g-none')), el('p', {}, t('g-none-text')), el('bdi', { dir: 'ltr' }, page.path)),
    el('div.acts', {}, button(t('g-init'), make, '.main')));
}

/** Reads everything of the page again. */
async function reload() {
  await work('state');
}

/** Runs one command and shows the new state, or Git's own words. */
async function work(name, input = {}, done) {
  const mine = page;
  if (!mine || mine.busy) return false;
  mine.busy = name;
  mine.problem = null;
  draw();
  let good = false;
  try {
    const state = await git(name, mine.top, input);
    if (state) [mine.state, good] = [state, true];
    else if (!mine.state) return closePage(mine.shown);
  } catch (error) {
    mine.problem = error;
    // It may have done a part, as a merge with conflicts does.
    if (mine.state) mine.state = await call('git_state', { path: mine.top, trusted: trusted(mine.top) }).then(s => (s.ask ? mine.state : s), () => mine.state);
  } finally {
    mine.busy = null;
  }
  if (page !== mine) return good;
  if (name !== 'state') {
    mine.open = null;
    // The old lists stay on screen until the new ones are here.
    mine.read.clear();
    actions.changed();
    if (good && done) toast(done);
  }
  if (here?.top === mine.top && mine.state) setHere({ top: mine.top, state: mine.state });
  await show(mine.view);
  return good;
}

/** Changes the part of the page that is shown. */
async function show(view) {
  const mine = page;
  mine.view = view;
  try {
    if (view !== 'changes' && !mine.read.has(view)) {
      draw();
      mine.read.add(view);
      mine[view] = await git(view, mine.top) ?? [];
      if (view === 'log') mine.whole = false;
    }
  } catch (error) {
    mine.problem = error;
    mine.log ??= [];
    mine.branches ??= [];
  }
  if (page === mine) draw();
}

function draw() {
  const { state, body, busy, problem, view } = page;
  if (!state) {
    return body.replaceChildren(problem ? trouble(problem) : el('div.wait', {}, el('i.spin'), el('b', {}, t('t-looking'))));
  }
  const at = body.scrollTop;
  const field = body.contains(document.activeElement) && document.activeElement.dataset.keep ? document.activeElement : null;
  const [from, to] = [field?.selectionStart, field?.selectionEnd];
  const tabs = [['changes', 'g-changes'], ['log', 'g-log'], ['branches', 'g-branches']];
  body.replaceChildren(...[
    head(state),
    problem && trouble(problem),
    state.doing && el('div.problem', {}, el('b', {}, t(`g-doing-${state.doing}`)), el('p', {}, t('g-doing-text')),
      el('div.acts', {}, button(t('g-abort'), abort, '', !!busy))),
    el('div.seg', { role: 'tablist' }, tabs.map(([id, label]) => el('button', { role: 'tab', 'aria-selected': String(view === id), onclick: () => { page.commit = null; show(id); } }, t(label)))),
    ...(view === 'log' ? (page.commit ? commitView(page.commit) : logView()) : view === 'branches' ? branchesView() : changesView(state)),
  ].filter(Boolean));
  body.scrollTop = at;
  // Someone may be typing meanwhile.
  const next = field && body.querySelector(`[data-keep="${field.dataset.keep}"]`);
  next?.focus();
  next?.setSelectionRange?.(from, to);
}

const trouble = error => el('div.problem', { role: 'alert' }, el('b', {}, errorText(error)),
  error.detail && /^(git-failed|bad-branch-name)$/.test(error.code) && el('pre', { dir: 'ltr' }, error.detail));

function head(state) {
  const { busy, top } = page;
  const sending = state.ahead > 0 || (!state.upstream && !state.detached && !state.fresh);
  return el('div.repo', {},
    el('div.title', {}, glyph('branch'), el('div', {}, el('b', {}, el('bdi', {}, baseName(top))),
      el('button.link', { title: t('g-branches'), onclick: () => show('branches') }, el('bdi', {}, nameOf(state)))), busy && el('i.spin')),
    el('div.pills', {}, pills(state, false), !state.ahead && !state.behind && state.upstream && pill('good', t('g-same'))),
    state.remote
      ? el('div.sync', {},
        button(t('g-push'), () => work('push', {}, t('g-pushed')), sending ? '.main' : '', !!busy || !sending, 'up'),
        button(t('g-pull'), () => work('pull', {}, t('g-pulled')), state.behind && !sending ? '.main' : '', !!busy || !state.upstream, 'down'),
        button(t('g-fetch'), () => work('fetch', {}, t('g-fetched')), '', !!busy, 'refresh'))
      : el('p.dim', {}, t('g-no-server')));
}

async function abort() {
  const yes = await ask({ title: t('g-abort-title'), text: t('g-abort-text'), buttons: [{ label: t('cancel'), value: false }, { label: t('g-abort'), value: true, style: 'danger' }] });
  if (yes) work('abort');
}

/* ---------- changes ---------- */

function changesView(state) {
  const { busy } = page;
  const conflicts = state.files.filter(f => f.conflict);
  const staged = state.files.filter(f => !f.conflict && f.staged !== '.');
  const rest = state.files.filter(f => !f.conflict && f.unstaged !== '.');
  const paths = files => files.flatMap(f => (f.from ? [f.from, f.path] : [f.path]));
  const stage = files => work('stage', { files: files.map(f => f.path) });
  const unstage = files => work('unstage', { files: paths(files) });
  const group = (label, files, kind, all) => files.length > 0 && el('section', {},
    el('h4', {}, `${t(label)} (${num(files.length)})`, all), files.slice(0, 500).flatMap(f => fileRow(f, kind, { stage, unstage })));
  const commit = async () => {
    const message = page.message;
    if (!staged.length && !await work('stage', { files: rest.map(f => f.path) })) return;
    if (await work('commit', { message }, t('g-committed'))) {
      page.message = '';
      draw();
    }
  };
  const can = () => !busy && !conflicts.length && staged.length + rest.length > 0 && page.message.trim() !== '';
  const send = button(t(staged.length || !rest.length ? 'g-commit' : 'g-commit-all'), commit, '.main', !can());
  const text = el('textarea', { rows: 3, dir: 'auto', value: page.message, placeholder: t('g-message'), 'aria-label': t('g-message'), 'data-keep': 'message',
    oninput: () => { page.message = text.value; send.disabled = !can(); },
    onkeydown: e => { if (e.key === 'Enter' && (e.ctrlKey || e.metaKey) && can()) { e.preventDefault(); commit(); } } });
  return [
    state.files.length ? el('div.commit', {}, text, el('div.acts', {}, send)) : el('div.all-done', {}, el('i', {}, glyph('check')), el('b', {}, t('g-clean')), el('p', {}, t('g-clean-text'))),
    group('g-conflicts', conflicts, 'conflict'),
    group('g-staged', staged, 'staged', el('button.link', { onclick: () => unstage(staged) }, t('g-unstage-all'))),
    group('g-unstaged', rest, 'unstaged', el('button.link', { onclick: () => stage(rest) }, t('g-stage-all'))),
    state.more > 0 && el('p.dim', {}, t('g-more-files', { n: state.more })),
    state.stashes.length > 0 && el('section', {}, el('h4', {}, `${t('g-stashes')} (${num(state.stashes.length)})`),
      state.stashes.map(s => el('div.file', {}, el('span.name', {}, el('bdi', {}, s.subject), el('small', {}, date(s.time * 1000))),
        el('button.link', { onclick: () => work('stash_back', { name: s.name }, t('g-stash-back-done')) }, t('g-stash-back'))))),
  ];
}

function fileRow(file, kind, { stage, unstage }) {
  const letter = kind === 'staged' ? file.staged : letterOf(file);
  const key = `${kind}:${file.path}`;
  const folder = file.path.replace(/\/?[^/]+\/?$/, '');
  const discard = async () => {
    const yes = await ask({ title: t('g-discard-title', { name: baseName(file.at) }), text: t('g-discard-text'),
      buttons: [{ label: t('cancel'), value: false }, { label: t('g-discard'), value: true, style: 'danger' }] });
    if (yes) work('discard', { files: [file.path] }, t('g-discarded'));
  };
  return [
    el('div.file' + (page.open === key ? '.on' : ''), {},
      el(`i.letter.${kindOf(letter)}`, { title: t(`g-${kindOf(letter)}`) }, letter),
      el('button.name', { title: file.at, 'aria-expanded': String(page.open === key), onclick: () => toggleDiff(key, { files: [file.path], staged: kind === 'staged' }) },
        el('bdi', {}, baseName(file.at)), folder && el('small', {}, el('bdi', {}, folder))),
      tool('home', 't-show', () => actions.show(file.at)),
      kind !== 'staged' && kind !== 'conflict' && !page.state.fresh && tool('undo', 'g-discard', discard),
      kind === 'staged' ? tool('minus', 'g-unstage', () => unstage([file])) : tool('add', kind === 'conflict' ? 'g-solved' : 'g-stage', () => stage([file]))),
    page.open === key && diffBox(),
  ];
}

/* ---------- what changed in a file ---------- */

async function toggleDiff(key, input) {
  const mine = page;
  mine.open = mine.open === key ? null : key;
  mine.diff = null;
  draw();
  if (!mine.open) return;
  const diff = await git('diff', mine.top, input).catch(error => ({ error }));
  if (page !== mine || mine.open !== key) return;
  mine.diff = diff;
  draw();
}

function diffBox() {
  const { diff } = page;
  if (!diff) return el('div.diff', {}, el('i.spin'));
  if (diff.error) return trouble(diff.error);
  if (diff.text == null || /^Binary files /m.test(diff.text.slice(0, 2000))) return el('p.dim', {}, t('g-binary'));
  const lines = diff.text.replace(/\n$/, '').split('\n');
  const start = lines.findIndex(l => l.startsWith('@@'));
  const body = diff.new ? lines.map(l => `+${l}`) : start < 0 ? [] : lines.slice(start);
  if (!body.length) return el('p.dim', {}, t('g-no-lines'));
  const kind = line => ({ '+': '.add', '-': '.cut', '@': '.at' }[line[0]] ?? '');
  return el('div.diff', { dir: 'ltr' }, body.slice(0, 1500).map(line => el(`div${kind(line)}`, {}, line || ' ')),
    (diff.truncated || body.length > 1500) && el('p.dim', { dir: 'auto' }, t('g-diff-cut')));
}

/* ---------- history ---------- */

const STEP = 13;
const HIGH = 46;

/** For every commit its lane, and the lines through its row: [from, to, half]. */
export function lanes(commits) {
  let open = [];
  return commits.map(({ id, parents }) => {
    let lane = open.indexOf(id);
    if (lane < 0) {
      lane = open.indexOf(null);
      if (lane < 0) lane = open.length;
    }
    const lines = [];
    const next = open.map((waiting, i) => {
      if (waiting == null) return null;
      lines.push([i, waiting === id ? lane : i, 'top']);
      return waiting === id ? null : waiting;
    });
    parents.forEach((parent, n) => {
      let to = next.indexOf(parent);
      if (to < 0 || n === 0) {
        to = n === 0 ? lane : next.findIndex((w, i) => w == null && i !== lane);
        if (to < 0) to = Math.max(next.length, lane + 1);
        while (next.length < to) next.push(null);
        next[to] = parent;
      }
      lines.push([lane, to, 'bottom']);
    });
    next.forEach((waiting, i) => { if (waiting != null && open[i] === waiting && i !== lane) lines.push([i, i, 'bottom']); });
    while (next.length && next.at(-1) == null) next.pop();
    open = next;
    return { lane, lines };
  });
}

function graph({ lane, lines }, wide, local) {
  const NS = 'http://www.w3.org/2000/svg';
  const node = (name, set) => {
    const made = document.createElementNS(NS, name);
    for (const [k, v] of Object.entries(set)) made.setAttribute(k, v);
    return made;
  };
  const x = i => 8 + i * STEP;
  const half = HIGH / 2;
  const svg = node('svg', { width: wide * STEP + 6, height: HIGH, class: 'graph', 'aria-hidden': 'true' });
  for (const [from, to, part] of lines) {
    const [a, b] = part === 'top' ? [0, half] : [half, HIGH];
    svg.append(node('path', { d: from === to ? `M${x(from)} ${a}V${b}` : `M${x(from)} ${a}C${x(from)} ${(a + b) / 2} ${x(to)} ${(a + b) / 2} ${x(to)} ${b}`, class: `lane${(part === 'top' ? from : to) % 6}` }));
  }
  svg.append(node('circle', { cx: x(lane), cy: half, r: 4, class: `lane${lane % 6}${local ? ' local' : ''}` }));
  return svg;
}

function refPill(ref) {
  const name = ref.replace(/^HEAD -> /, '').replace(/^tag: /, '').replace(/^refs\/(heads|remotes|tags)\//, '');
  if (/\/HEAD$/.test(name) || name === 'HEAD') return null;
  const kind = ref.startsWith('HEAD -> ') ? 'current' : ref.startsWith('tag: ') ? 'tagged' : ref.startsWith('refs/remotes/') ? 'remote' : 'local';
  return pill(kind, el('bdi', {}, name), t(`g-ref-${kind}`));
}

function logView() {
  const { log } = page;
  if (!log) return [el('div.wait', {}, el('i.spin'))];
  if (!log.length) return [el('p.empty', {}, t('g-no-commits'))];
  const rows = lanes(log);
  const wide = Math.min(9, Math.max(...rows.map(r => Math.max(r.lane, ...r.lines.flatMap(([a, b]) => [a, b])))) + 1);
  const more = async () => {
    const mine = page;
    const next = await git('log', mine.top, { skip: mine.log.length }).catch(showError);
    if (!next || page !== mine || !mine.log) return;
    mine.log = [...mine.log, ...next];
    mine.whole = next.length < 150;
    draw();
  };
  return [
    el('div.log', {}, log.map((c, i) => el('button.commit-row', { onclick: () => openCommit(c) }, graph(rows[i], wide, c.local),
      el('span', {}, el('b', { dir: 'auto' }, c.subject), el('small', {}, c.local && pill('ahead', t('g-not-sent')), c.refs.map(refPill).filter(Boolean),
        el('bdi', {}, c.author), el('span', {}, date(c.time * 1000))))))),
    log.length % 150 === 0 && !page.whole && el('div.acts', {}, button(t('g-more'), more)),
  ];
}

async function openCommit(commit) {
  const mine = page;
  mine.commit = commit;
  mine.open = null;
  mine.body.scrollTop = 0;
  draw();
  if (commit.files) return;
  try {
    Object.assign(commit, await git('show', mine.top, { name: commit.id }));
  } catch (error) {
    mine.problem = error;
  }
  if (page === mine) draw();
}

function commitView(commit) {
  const rest = commit.message?.split('\n').slice(1).join('\n').trim();
  return [
    el('div.one', {}, el('h3', { dir: 'auto' }, commit.subject), rest && el('p.words', { dir: 'auto' }, rest),
      el('p.dim', {}, el('bdi', {}, commit.author), ' ', el('span', {}, date(commit.time * 1000)), ' ', el('code', { dir: 'ltr' }, commit.id.slice(0, 8))),
      el('small', {}, commit.local && pill('ahead', t('g-not-sent')), commit.refs.map(refPill).filter(Boolean))),
    commit.files ? el('h4', {}, `${t('g-files')} (${num(commit.files.length)})`) : el('i.spin'),
    ...(commit.files ?? []).slice(0, 500).flatMap(f => {
      const key = `${commit.id}:${f.path}`;
      const cut = f.path.lastIndexOf('/');
      return [el('div.file' + (page.open === key ? '.on' : ''), {}, el(`i.letter.${kindOf(f.kind)}`, { title: t(`g-${kindOf(f.kind)}`) }, f.kind),
        el('button.name', { title: f.path, 'aria-expanded': String(page.open === key), onclick: () => toggleDiff(key, { files: [f.path], name: commit.id }) },
          el('bdi', {}, f.path.slice(cut + 1)), cut > 0 && el('small', {}, el('bdi', {}, f.path.slice(0, cut))))),
      page.open === key && diffBox()];
    }),
    el('div.acts', {}, button(t('back'), () => { page.commit = null; draw(); })),
  ];
}

/* ---------- branches ---------- */

function branchesView() {
  const { branches, state, busy } = page;
  if (!branches) return [el('div.wait', {}, el('i.spin'))];
  const mine = branches.filter(b => !b.remote);
  const known = new Set(mine.flatMap(b => [b.upstream, b.name]));
  // A branch that is here too is not listed twice.
  const others = branches.filter(b => b.remote && !known.has(b.name) && !known.has(b.name.slice(b.name.indexOf('/') + 1)));
  const turn = b => work('switch', { name: b.name }, t('g-switched', { name: b.remote ? b.name.slice(b.name.indexOf('/') + 1) : b.name }));
  const merge = async b => {
    const yes = await ask({ title: t('g-merge-title', { from: b.name, to: state.branch }), text: t('g-merge-text'), buttons: [{ label: t('cancel'), value: false }, { label: t('g-merge'), value: true, style: 'main' }] });
    if (yes) work('merge', { name: b.name }, t('g-merged'));
  };
  const remove = async b => {
    const yes = await ask({ title: t('g-remove-title', { name: b.name }), text: t('g-remove-text'), buttons: [{ label: t('cancel'), value: false }, { label: t('g-remove'), value: true, style: 'danger' }] });
    if (yes) work('branch_remove', { name: b.name });
  };
  const more = (b, event) => {
    const box = event.currentTarget.getBoundingClientRect();
    menu(document.documentElement.dir === 'rtl' ? box.right : box.left, box.bottom + 2, [
      { icon: 'check', label: t('g-switch'), run: () => turn(b), off: b.current },
      { icon: 'branch', label: t('g-merge-into', { name: state.branch }), run: () => merge(b), off: b.current || state.detached },
      !b.remote && null, !b.remote && { icon: 'trash', label: t('g-remove'), run: () => remove(b), off: b.current },
    ].filter(entry => entry !== false));
  };
  const row = b => el('div.file.branch' + (b.current ? '.on' : ''), {},
    glyph(b.current ? 'check' : 'branch'),
    el('button.name', { title: b.current ? b.name : t('g-switch'), disabled: b.current || !!busy, onclick: () => turn(b) }, el('bdi', {}, b.name), el('small', { dir: 'auto' }, b.subject)),
    b.ahead > 0 && pill('ahead', `↑${num(b.ahead)}`, t('g-n-ahead', { n: b.ahead })), b.behind > 0 && pill('behind', `↓${num(b.behind)}`, t('g-n-behind', { n: b.behind })),
    !b.remote && (!b.upstream || b.gone) && pill('ahead', t(b.gone ? 'g-gone-there' : 'g-never')),
    el('button.tool', { title: t('g-more-acts'), 'aria-label': t('g-more-acts'), onclick: e => more(b, e) }, glyph('more')));
  const input = el('input', { type: 'text', dir: 'ltr', placeholder: t('g-new-name'), 'aria-label': t('g-new-name'), 'data-keep': 'branch', value: page.name ?? '', oninput: () => { page.name = input.value; },
    onkeydown: e => { if (e.key === 'Enter') { e.preventDefault(); make(); } } });
  // Where the new branch starts: the current one, unless another is chosen.
  const start = branches.find(b => b.name === page.from) ?? branches.find(b => b.current);
  const group = (label, all) => all.length > 0 && el('optgroup', { label: t(label) }, all.map(b => el('option', { value: b.name, selected: b === start }, b.name)));
  const source = el('select', { 'data-keep': 'source', disabled: !!busy, onchange: () => { page.from = source.value; } },
    !start && el('option', { value: '', selected: true }, t('g-detached')), group('g-here', mine), group('g-there', branches.filter(b => b.remote)));
  const make = async () => {
    const name = input.value.trim();
    if (name && await work('branch', { name, from: source.value }, t('g-switched', { name })) && page) {
      page.name = '';
      page.from = null;
      draw();
    }
  };
  return [
    el('div.new-branch', {}, input, el('label', {}, el('span', {}, t('g-from')), source), button(t('g-new-branch'), make, '.main', !!busy)),
    el('h4', {}, `${t('g-here')} (${num(mine.length)})`), ...mine.slice(0, 300).map(row),
    others.length > 0 && el('h4', {}, `${t('g-there')} (${num(others.length)})`), ...others.slice(0, 300).map(row),
  ];
}
