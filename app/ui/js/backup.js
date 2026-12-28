import { choices } from './tools.js';
import { el } from './dom.js';
import { call } from './backend.js';
import { glyph } from './icons.js';
import { t, size, date, errorText } from './i18n.js';
import { ask, showError, toast } from './dialogs.js';
import { openPage, reveal } from './panel.js';
import { nameOf as diskName } from './sidebar.js';
import { baseName, isInside } from './paths.js';

let page = null; // { body, view, … } while the page is open.
let actions = { go() {}, disks: () => [], home: () => '/' };
/* Typed rules survive a closed page until they are saved or thrown away. */
let draft = null; // { id, text }

export const setBackupActions = next => { actions = next; };

const path = text => el('bdi', { dir: 'ltr' }, text);
const button = (label, onclick, style = '', off = false) => el(`button.btn${style}`, { onclick, disabled: off }, t(label));

function open(view) {
  const body = el('div.health.backup');
  const mine = page = { body, view };
  mine.shown = openPage('backup', t('backup'), body, () => {
    if (page === mine) page = null;
    // The plan holds the destination, so nobody else could use it.
    if (mine.job) call('job', { id: mine.job, action: 'cancel' }).catch(() => {});
    if (mine.view === 'plan') call('backup_drop').catch(() => {});
  });
  return mine;
}

const fill = (...parts) => page?.body.replaceChildren(...parts.flat().filter(Boolean));

/** What a person can do about it, with the technical text only where it helps. */
function problem(failure) {
  const technical = ['bad-rules', 'bad-backup', 'other-backup'].includes(failure.code);
  return el('div.problem', {}, el('b', {}, errorText(failure)), technical && el('pre', { dir: 'ltr' }, failure.detail));
}

/* ---------- the list ---------- */

/** When the disk of a backup is connected: offers its plan, starts nothing. */
export async function disksArrived(paths) {
  const all = await call('backup_list').catch(() => []);
  const one = all.find(b => b.ready && !b.problem && paths.some(p => isInside(b.to, p)));
  if (one) toast(t('b-arrived', { name: one.name }), { label: t('b-plan'), stay: 30000, run: () => plan(one.id, one.name) });
}

export async function openBackups() {
  if (page) return reveal(page.shown);
  const mine = open('list');
  if (draft) return edit(draft.id, draft.text);
  await showList(mine);
}

async function showList(mine = page) {
  if (!mine) return;
  mine.view = 'list';
  let all;
  try {
    all = await call('backup_list');
  } catch (error) {
    return fill(problem(error));
  }
  if (page !== mine || mine.view !== 'list') return;
  const upload = el('input', { type: 'file', accept: '.toml,.txt', hidden: true, onchange: async () => {
    const [file] = upload.files;
    if (file) edit(null, await file.text());
  } });
  fill(
    all.length ? all.map(row) : el('p.wait', {}, t('b-none')),
    upload,
    el('div.acts', {}, button('b-upload', () => upload.click()), button('b-new', () => form(), all.length ? '' : '.main')),
  );
}

function row(backup) {
  const { id, name, source, to, ready, last } = backup;
  const usable = !backup.problem;
  const small = (label, run) => el('button.link', { onclick: run }, t(label));
  return el('div.volume.saved', {},
    el('div', {},
      el('div.title', {}, el('b', { dir: 'auto' }, name)),
      source && el('p', {}, `${t('b-from')} `, path(source)),
      to && el('p', {}, `${t('b-to')} `, path(to)),
      backup.encrypt.length > 0 && el('p', {}, `${t('b-encrypted')} `, path(backup.encrypt.join(' '))),
      backup.problem ? problem(backup.problem)
        : el('p', {}, !ready ? t('b-not-ready') : last ? t(last.complete ? 'b-last' : 'b-last-some', { when: date(last.time * 1000), n: last.issues }) : t('b-never')),
      el('div.links', {},
        small('b-edit', () => editSaved(id)),
        usable && ready && small('b-verify', () => run('backup_verify', { id })),
        usable && ready && small('b-restore', () => restore(backup)),
        usable && small('b-encrypt', () => encryption(backup)),
        small('b-forget', () => forget(backup)))),
    usable && (ready ? button('b-plan', () => plan(id, name), '.main') : button('b-prepare', () => prepare(id, name), '.main')));
}

async function run(name, input) {
  try {
    await call(name, input);
  } catch (error) {
    showError(error);
  }
}

async function forget({ id, name }) {
  const sure = await ask({
    title: t('b-forget-title', { name }), text: t('b-forget-text'),
    buttons: [{ label: t('cancel'), value: false }, { label: t('b-forget'), value: true, style: 'main' }],
  });
  if (!sure) return;
  await call('backup_remove', { id }).catch(showError);
  showList();
}

async function restore({ id, name }) {
  const places = [{ label: t('home'), path: actions.home() }, ...actions.disks().filter(d => d.path && !d.system).map(d => ({ label: diskName(d), path: d.path }))];
  const to = await ask({
    title: t('b-restore-title', { name }), text: t('b-restore-text'),
    buttons: [{ label: t('cancel'), value: null }, ...places.map(p => ({ label: p.label, value: p.path }))],
  });
  if (!to) return;
  try {
    await call('backup_restore', { id, to });
  } catch (error) {
    if (error.code === 'locked') unlock({ id, to }, name);
    else showError(error);
  }
}

/* ---------- encrypted files ---------- */

const secret = (label, fresh) => {
  const input = el('input', { type: 'password', dir: 'ltr', autocomplete: fresh ? 'new-password' : 'off' });
  return { input, row: el('label.entry', {}, el('span', {}, t(label)), input) };
};

/** Asks for the password of a restore until it fits or the person gives up. */
function unlock(input, name) {
  if (page) page.view = 'unlock';
  else open('unlock');
  const password = secret('b-password');
  const note = el('div');
  const go = async () => {
    try {
      await call('backup_restore', { ...input, password: password.input.value });
      showList();
    } catch (error) {
      note.replaceChildren(problem(error));
      password.input.select();
    }
  };
  password.input.addEventListener('keydown', e => e.key === 'Enter' && go());
  fill(el('h4', {}, name), el('p', {}, t('b-unlock-text')), password.row, note,
    el('div.acts', {}, button('cancel', () => showList()), button('b-restore', go, '.main')));
  password.input.focus();
}

const SENSITIVE = '.env* *.pem *.key *.p12 *.pfx *.jks id_rsa id_ed25519';

function encryption({ id, name, encrypt }) {
  page.view = 'encrypt';
  const has = encrypt.length > 0;
  const files = el('input', { type: 'text', dir: 'ltr', value: has ? encrypt.join(' ') : SENSITIVE });
  const [first, again] = [secret('b-password', true), secret('b-password-again', true)];
  const note = el('div');
  const save = async () => {
    const password = first.input.value;
    if (!has && password !== again.input.value) return note.replaceChildren(el('div.problem', {}, el('b', {}, t('b-password-differs'))));
    note.replaceChildren(el('i.spin'));
    try {
      await call('backup_encrypt', { id, patterns: files.value.split(/\s+/).filter(Boolean), password });
      plan(id, name);
    } catch (error) {
      note.replaceChildren(problem(error));
    }
  };
  fill(el('h4', {}, t('b-encrypt')), el('p', {}, t('b-encrypt-text')), el('label.entry', {}, el('span', {}, t('b-encrypt-files')), files),
    first.row, !has && again.row, el('div.problem', {}, el('b', {}, t('b-password-lost'))), note,
    el('div.acts', {}, button('cancel', () => showList()), button('b-encrypt-do', save, '.main')));
  first.input.focus();
}

/* ---------- a new one ---------- */

export function newBackup(source) {
  open('new');
  form(source);
}

function form(source = '') {
  page.view = 'new';
  const field = (label, value, dir) => {
    const input = el('input', { type: 'text', value, dir });
    return { input, row: el('label.entry', {}, el('span', {}, t(label)), input) };
  };
  const other = actions.disks().find(d => d.path && !d.system);
  const place = name => (other ? `${other.path}/Backup/${name}` : '');
  const from = field('b-source', source, 'ltr');
  const name = field('b-name', baseName(source), 'auto');
  const to = field('b-dest', source ? place(baseName(source)) : '', 'ltr');
  // Fills in the rest until the person types there.
  for (const f of [name, to]) f.input.addEventListener('input', () => { f.typed = true; });
  from.input.addEventListener('input', () => {
    const last = baseName(from.input.value);
    if (!name.typed) name.input.value = last;
    if (!to.typed) to.input.value = last && place(last);
  });
  const note = el('div');
  const make = async () => {
    let id;
    try {
      const text = await call('backup_draft', { name: name.input.value.trim(), source: from.input.value.trim(), to: to.input.value.trim() });
      id = await call('backup_save', { id: null, text });
      await call('backup_prepare', { id });
    } catch (error) {
      // Do not leave a broken one in the list; the form still has everything.
      if (id) await call('backup_remove', { id }).catch(() => {});
      return note.replaceChildren(problem(error));
    }
    plan(id, name.input.value.trim());
  };
  fill(el('h4', {}, t('b-new')), from.row, name.row, to.row, el('p', {}, t('b-new-text')), note,
    el('div.acts', {}, button('cancel', () => showList()), button('b-make', make, '.main')));
  (source ? to : from).input.focus();
}

async function prepare(id, name) {
  try {
    await call('backup_prepare', { id });
  } catch (error) {
    return showError(error);
  }
  plan(id, name);
}

/* ---------- rules and their tester ---------- */

async function editSaved(id) {
  try {
    edit(id, await call('backup_text', { id }));
  } catch (error) {
    showError(error);
  }
}

function edit(id, text) {
  if (!page) return;
  page.view = 'edit';
  draft = { id, text };
  const area = el('textarea', { value: text, dir: 'ltr', 'aria-label': t('b-rules') });
  area.spellcheck = false;
  const file = el('input', { type: 'text', dir: 'ltr', placeholder: t('b-test-hint'), 'aria-label': t('b-test') });
  const answer = el('div.answer');
  const note = el('div');
  let latest = 0;
  const test = async () => {
    draft.text = area.value;
    note.replaceChildren();
    const mine = ++latest;
    if (!file.value.trim()) return answer.replaceChildren();
    try {
      const result = await call('backup_test', { text: area.value, file: file.value.trim() });
      if (mine === latest) answer.replaceChildren(verdict(result));
    } catch (error) {
      if (mine === latest) answer.replaceChildren(problem(error));
    }
  };
  let wait;
  const soon = () => { draft.text = area.value; clearTimeout(wait); wait = setTimeout(test, 150); };
  area.addEventListener('input', soon);
  file.addEventListener('input', soon);
  const save = async () => {
    try {
      await call('backup_save', { id, text: area.value });
    } catch (error) {
      return note.replaceChildren(problem(error));
    }
    clearTimeout(wait);
    draft = null;
    showList();
  };
  fill(el('h4', {}, t('b-rules')), area, note, el('h4', {}, t('b-test')), file, answer,
    el('div.acts', {}, button('cancel', () => { clearTimeout(wait); draft = null; showList(); }), button('b-save', save, '.main')));
}

/** The rule that decided, in words. */
function why({ rule, kind, pattern, file, number }) {
  // Keeps the dot of `.env` on its own side in a Persian sentence.
  const ltr = text => `\u2066${text ?? ''}\u2069`;
  return t(`w-${rule}`, { kind: ltr(kind), pattern: ltr(pattern), number, file: ltr(baseName((file ?? '').replaceAll('\\', '/'))) });
}

const DECISIONS = { include: 'good', exclude: 'bad', ask: 'watch' };

function verdict(result) {
  return el(`p.decision.${DECISIONS[result.decision]}`, {},
    el('b', {}, t(`d-${result.decision}`)), el('span', {}, why(result.why)),
    result.method && el('span', {}, t(`m-${result.method}`)),
    !result.exists && el('small', {}, t('b-no-file')));
}

/* ---------- a plan ---------- */

async function plan(id, name, options = {}) {
  if (page) reveal(page.shown);
  else open('plan');
  const mine = page;
  Object.assign(mine, { view: 'plan', id, name, job: null, wait: el('p') });
  fill(el('div.wait', {}, el('b', {}, t('b-planning')), mine.wait), el('div.acts', {}, button('cancel', () => leavePlan(mine))));
  try {
    const job = await call('backup_plan', { id, ...options });
    // A small plan can be ready before this answer is.
    if (page === mine && !mine.ready) mine.job = job;
    mine.ready = false;
  } catch (error) {
    if (page === mine) fill(problem(error), el('div.acts', {}, button('back', () => showList(mine))));
  }
}

function leavePlan(mine) {
  if (mine.job) call('job', { id: mine.job, action: 'cancel' }).catch(() => {});
  else call('backup_drop').catch(() => {});
  mine.job = null;
  showList(mine);
}

export function backupProgress({ label, progress }) {
  if (label === 'plan' && page?.view === 'plan' && page.wait && progress.total_files) {
    page.wait.textContent = t('b-compared', { n: progress.files, all: progress.total_files });
  }
}

const part = (label, n, lines) => n > 0 && el('details', {}, el('summary', {}, t(label, { n })),
  el('ul.paths', {}, lines, n > lines.length && lines.length === 300 && el('li', {}, t('b-more', { n: n - lines.length }))));

const issueLine = i => el('li', {}, el('bdi', { dir: 'ltr' }, i.path), el('span', {}, t(`i-${i.kind}`)));

function showPlan(result, job) {
  const { blocked, issues, gone, left_out: left } = result;
  const { id, name } = page;
  const nothing = result.up_to_date;
  const again = options => () => plan(id, name, options);
  const start = async () => {
    // Said first: a small backup can end before the answer to `backup_run` is here.
    page.view = 'started';
    toast(t('b-started'));
    try {
      await call('backup_run', { plan: job });
    } catch (error) {
      showError(error);
    }
    showList();
  };
  const { questions } = result;
  const { picked, nodes } = choices(questions.map(p => ({ key: p, on: true, node: el('div', {}, path(p)) })), () => {});
  const answer = async () => {
    try {
      await call('backup_decide', { id, keep: questions.filter(p => picked.has(p)), drop: questions.filter(p => !picked.has(p)) });
      again({})();
    } catch (error) {
      showError(error);
    }
  };
  const small = !result.files && !nothing && t('b-small');
  const leftFiles = left.reduce((n, g) => n + g.count, 0);
  fill(
    el('div.verdict' + (blocked ? '.bad' : issues.count ? '.watch' : ''), {}, glyph('disk'), el('div', {},
      el('b', {}, blocked ? t('b-blocked') : nothing ? t('b-nothing') : small || t('b-will-copy', { n: result.files, size: size(result.bytes) })),
      el('p', {}, el('bdi', {}, name), el('span', {}, t('b-same', { n: result.same })), gone.count > 0 && el('span', {}, t('b-gone', { n: gone.count }))))),
    blocked && el('div.problem', {}, el('b', {}, blocked.blocked === 'no-space'
      ? t('x-no-space', { needed: size(blocked.needed), free: size(blocked.free) }) : t(`x-${blocked.blocked}`, { n: blocked.gone, all: blocked.known }))),
    questions.length > 0 && el('div.questions', {}, el('b', {}, t('b-ask')), el('p', {}, t('b-ask-text')), nodes),
    result.moved > 0 && el('p.aside', {}, t('b-moved', { n: result.moved })),
    result.environments > 0 && el('p.aside', {}, t('b-env', { n: result.environments })),
    result.kept_despite_rules > 0 && el('p.aside', {}, t('b-kept', { n: result.kept_despite_rules })),
    part('b-list-issues', issues.count, issues.list.map(issueLine)),
    part('b-list-copy', result.files, result.copies.map(c => el('li', {}, el('bdi', { dir: 'ltr' }, c.path), el('span', {}, t(`r-${c.reason}`))))),
    part('b-list-gone', gone.count, gone.list.map(p => el('li', {}, path(p)))),
    part('b-list-left', leftFiles, left.map(g => el('li', {}, el('bdi', { dir: 'ltr' }, g.example), el('span', {}, [why(g.why), g.count > 1 && t('b-alike', { n: g.count })].filter(Boolean).join(' '))))),
    el('div.acts', {},
      button('back', () => { call('backup_drop').catch(() => {}); showList(); }),
      button('b-full', again({ full: true })),
      blocked?.blocked === 'mass-removal' && button('b-allow', again({ allow_mass_removal: true })),
      questions.length ? button('b-answer', answer, '.main') : !blocked && !nothing && button('b-start', start, '.main')),
  );
}

/** The end of any backup job. */
export async function backupEnded({ id, step, job, result, error }, state) {
  if (step === 'plan') {
    if (page?.view !== 'plan' || page.id !== id || (page.job && page.job !== job)) {
      if (result) call('backup_drop').catch(() => {});
      return;
    }
    page.ready = page.job == null;
    page.job = null;
    if (error) return fill(problem(error), el('div.acts', {}, button('back', () => showList())));
    if (state !== 'cancelled') showPlan(result, job);
    return;
  }
  if (state === 'cancelled') return toast(t(step === 'backup' ? 'b-cancelled' : 'b-stopped'));
  if (error) return showError(error);
  if (page?.view === 'list') showList();
  const { issues, setup = [] } = result;
  const title = step === 'backup' ? (!result.copied && result.moved ? t('b-done-moved', { n: result.moved }) : t('b-done', { n: result.copied, size: size(result.bytes) }))
    : step === 'verify' ? t(issues.count ? 'b-verified-bad' : 'b-verified', { n: issues.count || result.good }) : t('b-restored', { n: result.files });
  if (!issues.count && step !== 'restore') return toast(title);
  // Never pushes away what the person is typing.
  if (page && page.view !== 'list') return toast(title);
  const show = await ask({
    title, text: issues.count ? t('b-attention', { n: issues.count }) : t(setup.length ? 'b-restored-setup' : 'b-restored-text'),
    list: issues.count ? issues.list.map(i => `${i.path}: ${t(`i-${i.kind}`)}`) : setup.map(s => (s.folder ? `cd '${s.folder.replaceAll("'", "'\\''")}' && ${s.command}` : s.command)), code: !issues.count,
    buttons: [step === 'restore' && { label: t('h-show'), value: true }, { label: t('ok'), value: false, style: 'main' }].filter(Boolean),
  });
  if (show) actions.go(result.to);
}
