import { el } from './dom.js';
import { call } from './backend.js';
import { t, date, size, errorText } from './i18n.js';
import { ask, showError, toast } from './dialogs.js';
import { allDisks, allPlaces, nameOf } from './sidebar.js';
import { baseName, joined, isInside } from './paths.js';
import { choose, pathField } from './chooser.js';
import { showRules } from './rules.js';
import { backupHome, button, fill, pageNow, path, plan, problem, showList } from './backup.js';

/* Lists: many folders, one disk. They run when the disk is connected. */

/* A list that is being written survives a closed page, like typed rules do. */
let draft = null;
export const listDraft = () => draft;

const small = (label, run) => el('button.link', { onclick: run }, t(label));

export async function runList(id, name) {
  try {
    await call('batch_run', { id });
    toast(t('l-started', { name }));
  } catch (error) {
    showError(error);
  }
}

/** Starts or offers the lists of disks that were just connected. Says whether there was one. */
export async function listsArrived(paths) {
  const all = await call('batch_list').catch(() => []);
  const here = all.filter(list => !list.problem && list.at && paths.includes(list.at));
  for (const list of here.filter(one => one.auto)) await runList(list.id, list.name);
  const offer = here.find(list => !list.auto);
  if (offer) toast(t('l-arrived', { name: offer.name }), { label: t('l-run'), stay: 30000, run: () => runList(offer.id, offer.name) });
  return here.length > 0;
}

/** What happened to one folder, in a few words. */
function outcome(folder) {
  if (folder.error) return { bad: true, text: errorText(folder.error) };
  if (folder.blocked) {
    const { blocked, needed, free, gone, known } = folder.blocked;
    return { bad: true, text: blocked === 'no-space' ? t('x-no-space', { needed: size(needed), free: size(free) }) : t(`x-${blocked}`, { n: gone, all: known }) };
  }
  const parts = [folder.copied ? t('l-copied', { n: folder.copied, size: size(folder.bytes) }) : folder.moved ? t('l-moved', { n: folder.moved }) : t('l-same')];
  if (folder.questions) parts.push(t('l-questions', { n: folder.questions }));
  if (folder.issues) parts.push(t('l-issues', { n: folder.issues }));
  return { bad: folder.questions > 0 || folder.issues > 0, text: parts.join(document.documentElement.lang === 'fa' ? '، ' : ', ') };
}

export function listRow(list) {
  const { id, name, last } = list;
  const links = [small('l-edit', () => editList(list)), small('b-forget', () => forget(list))];
  if (list.problem) {
    return el('div.volume.saved.list', {}, el('div', {}, el('div.title', {}, el('b', { dir: 'auto' }, name)), problem(list.problem), el('div.links', {}, links[1])));
  }
  const what = list.from_disk && list.whole ? t('l-what-whole') : t('l-what-folders', { n: list.folders.length });
  /** Opens the plan of one folder. It gets rules of its own for that. */
  const single = folder => async () => {
    try {
      const own = await call('batch_own', { id, folder: folder.name });
      plan(own.id, own.name);
    } catch (error) {
      showError(error);
    }
  };
  const results = last?.folders.map(folder => {
    const { bad, text } = outcome(folder);
    return el(`li${bad ? '.bad' : ''}`, {}, el('div', {}, path(folder.name), el('span', {}, text)), list.at && !folder.error && small('b-plan', single(folder)));
  });
  return el('div.volume.saved.list', {},
    el('div', {},
      el('div.title', {}, el('b', { dir: 'auto' }, name), el(`span.pill${list.at ? '.good' : ''}`, {}, t(list.at ? 'l-disk-on' : 'l-disk-off'))),
      el('p', {}, t(list.from_disk ? 'l-from' : 'l-to', { what, disk: `\u2068${list.disk.name}\u2069` })),
      el('p', {}, t(list.auto ? 'l-is-auto' : 'l-is-asked')),
      el('p', {}, last ? t(last.cancelled ? 'l-last-cut' : 'l-last', { when: date(last.time * 1000) }) : t('b-never')),
      el('div.links', {}, links),
      results?.length > 0 && el('details', { open: last.folders.some(f => outcome(f).bad) }, el('summary', {}, t('l-results')), el('ul.results', {}, results))),
    el('button.btn.main', { disabled: !list.at, title: list.at ? null : t('l-disk-off'), onclick: () => runList(id, name) }, t('l-run')));
}

async function forget({ id, name }) {
  const sure = await ask({
    title: t('b-forget-title', { name }), text: t('l-forget-text'),
    buttons: [{ label: t('cancel'), value: false }, { label: t('b-forget'), value: true, style: 'main' }],
  });
  if (!sure) return;
  await call('batch_remove', { id }).catch(showError);
  showList();
}

/** The end of a run. */
export function listEnded({ name, error, folders, cancelled }) {
  if (pageNow()?.view === 'list') showList();
  if (error) return showError(error);
  if (cancelled) return toast(t('b-cancelled'));
  const [copied, bytes] = folders.reduce(([n, b], f) => [n + (f.copied ?? 0), b + (f.bytes ?? 0)], [0, 0]);
  const bad = folders.filter(f => outcome(f).bad).length;
  if (bad) return toast(t('l-done-some', { name, n: bad }), { label: t('h-show'), stay: 30000, run: backupHome });
  toast(copied ? t('l-done', { name, n: copied, size: size(bytes) }) : t('l-done-same', { name }));
}

/* ---------- making one ---------- */

const disksToUse = () => allDisks().filter(d => d.id && d.path && !d.system && !d.network);

export async function newList() {
  const [disk] = disksToUse();
  try {
    draft = {
      id: null, name: '', disk: disk ? { id: disk.id, name: nameOf(disk) } : null, at: disk?.path ?? null,
      from_disk: false, whole: false, auto: true, place: disk ? joined(disk.path, 'Backup') : '', folders: [], own: [], rules: await call('batch_rules'),
    };
  } catch (error) {
    return showError(error);
  }
  listForm();
}

function editList(list) {
  const { last, ...rest } = structuredClone(list);
  // Paths inside the disk are shown as they are now, when it is connected.
  if (rest.at) {
    if (rest.from_disk) rest.folders = rest.folders.map(f => ({ ...f, path: joined(rest.at, f.path) }));
    else rest.place = joined(rest.at, rest.place);
  }
  draft = rest;
  listForm();
}

export function listForm() {
  const page = pageNow();
  if (!page || !draft) return;
  if (draft.editing) return generalRules();
  page.view = 'list-form';
  const list = draft;
  const again = () => { const { scrollTop } = page.body; listForm(); page.body.scrollTop = scrollTop; };
  const home = allPlaces().find(p => p.kind === 'home')?.path ?? '/';
  const note = el('div');

  const name = el('input', { type: 'text', dir: 'auto', value: list.name, placeholder: t('l-name-hint'), oninput: () => { list.name = name.value; } });
  const disks = disksToUse().map(d => ({ id: d.id, name: nameOf(d), at: d.path }));
  if (list.disk && !disks.some(d => d.id === list.disk.id)) disks.unshift({ ...list.disk, at: null });
  /** Another disk or direction needs other places. */
  const suggest = () => {
    list.place = list.from_disk ? joined(joined(home, 'Backup'), '') : list.at ? joined(list.at, 'Backup') : '';
    list.folders = [];
  };
  const pickDisk = el('select', { onchange: () => {
    const next = disks.find(d => d.id === pickDisk.value);
    const moved = list.from_disk || !list.at || !list.place;
    [list.disk, list.at] = [{ id: next.id, name: next.name }, next.at];
    if (moved && list.from_disk) list.folders = [];
    if (!list.from_disk) list.place = next.at ? joined(next.at, 'Backup') : '';
    again();
  } }, disks.map(d => el('option', { value: d.id, selected: d.id === list.disk?.id }, d.at ? d.name : `${d.name} (${t('l-disk-off')})`)));

  const card = (group, on, label, text, set) => el('label.card', {}, el('input', { type: 'radio', name: group, checked: on, onchange: set }),
    el('span', {}, el('b', {}, t(label)), el('small', {}, t(text))));
  const turn = from => () => { list.from_disk = from; list.whole = false; suggest(); again(); };

  const add = async () => {
    const found = await choose({ title: t('l-add'), start: list.folders.at(-1)?.path.replace(/[\\/][^\\/]*$/, '') || (list.from_disk ? list.at : home) });
    if (!found || pageNow() !== page) return;
    if (list.from_disk && (!list.at || !isInside(found.path, list.at) || found.path === list.at)) return showError({ code: 'other-disk' });
    if (!list.folders.some(f => f.path === found.path)) list.folders.push({ path: found.path, name: '' });
    again();
  };
  const folders = el('ul.folders', {}, list.folders.map(folder => el('li', {}, el('div', {}, path(folder.path),
    el('small', {}, t(list.own?.includes(folder.name) && folder.name ? 'l-own' : 'l-general'))),
  el('button.btn', { title: t('q-remove'), 'aria-label': `${t('q-remove')} ${baseName(folder.path)}`, onclick: () => { list.folders = list.folders.filter(f => f !== folder); again(); } }, '×'))));

  const place = pathField(list.from_disk ? 'l-place-here' : 'l-place-disk', list.place, { start: () => list.at ?? home, changed: value => { list.place = value; } });
  place.input.addEventListener('input', () => { list.place = place.input.value.trim(); });

  const save = async run => {
    try {
      if (!list.disk) throw { code: 'no-list-disk' };
      if (!list.folders.length && !(list.from_disk && list.whole)) throw { code: 'no-folders' };
      if (!list.name.trim()) list.name = list.disk.name;
      const { id, disk, from_disk, whole, auto, place: where, rules } = list;
      const saved = await call('batch_save', { id, name: list.name.trim(), disk, from_disk, whole, auto, place: where, rules, folders: list.folders });
      draft = null;
      await showList();
      if (run) runList(saved, list.name.trim());
    } catch (error) {
      note.replaceChildren(problem(error));
      note.scrollIntoView({ block: 'nearest' });
    }
  };
  fill(
    el('h4', {}, t(list.id ? 'l-edit' : 'l-new')), el('p.guide', {}, t('l-guide')),
    el('label.entry', {}, el('span', {}, t('b-name')), name),
    el('label.entry', {}, el('span', {}, t('l-disk')), disks.length ? pickDisk : el('p.hint', {}, t('l-no-disk'))),
    el('h4', {}, t('l-direction')),
    el('div.cards', {}, card('direction', !list.from_disk, 'l-to-disk', 'l-to-disk-text', turn(false)), card('direction', list.from_disk, 'l-from-disk', 'l-from-disk-text', turn(true))),
    el('h4', {}, t('l-folders')),
    list.from_disk && el('div.cards', {}, card('whole', list.whole, 'l-whole', 'l-whole-text', () => { list.whole = true; again(); }), card('whole', !list.whole, 'l-some', 'l-some-text', () => { list.whole = false; again(); })),
    !(list.from_disk && list.whole) && [folders, !list.folders.length && el('p.hint', {}, t('l-no-folders')),
      el('div.acts.start', {}, el('button.btn', { disabled: list.from_disk && !list.at, onclick: add }, t('l-add')))],
    place.row,
    el('h4', {}, t('l-rules')), el('p.hint', {}, t('l-rules-text')), el('div.acts.start', {}, button('l-rules-edit', generalRules)),
    el('label.tick.big', {}, el('input', { type: 'checkbox', checked: list.auto, onchange: e => { list.auto = e.target.checked; } }), el('span', {}, t('l-auto')), el('small', {}, t('l-auto-text'))),
    note,
    el('div.acts', {}, button('cancel', () => { draft = null; showList(); }), button('b-save', () => save(false), list.at ? '' : '.main'), list.at && button('l-save-run', () => save(true), '.main')),
  );
}

/** The rules for folders that have none of their own. */
async function generalRules() {
  const page = pageNow();
  const list = draft;
  page.view = 'edit';
  list.editing ??= { text: list.rules, step: 'what' };
  const back = () => { list.editing = null; listForm(); };
  try {
    await showRules(page.body, list.editing, {
      steps: ['what', 'compare', 'old'], home: () => null,
      head: () => [el('h4', {}, t('l-rules'))],
      acts: go => [button('cancel', back), button('l-rules-done', () => go(async () => { list.rules = list.editing.text; back(); }), '.main')],
    });
  } catch (error) {
    list.editing = null;
    showError(error);
  }
}
