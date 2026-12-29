import { $, copyText, el, onLeave } from './dom.js';
import { appWindow, call, clipboard, dragOut, onDragIn, onEvent } from './backend.js';
import { Grid } from './grid.js';
import { extension, glyph, kindOf } from './icons.js';
import * as i18n from './i18n.js';
import { TAG, TRASH, nameOf as diskName, allDisks, diskOf, drawSidebar, jobEvent, refreshDisks, refreshHealth, setPlaces, stopJobs, working } from './sidebar.js';
import { openHealth, rescued, scanEvent, setActions } from './health.js';
import { backupEnded, backupProgress, disksArrived, newBackup, openBackups, setBackupActions } from './backup.js';
import { editTag, forgetTag, isOwn, loadTags, tagName } from './tags.js';
import { listEnded } from './lists.js';
import { lookProgress, openLeftovers, openSpace, openTwins, setToolActions } from './tools.js';
import { openPalette, paletteFound } from './palette.js';
import { choose } from './chooser.js';
import { openWith } from './programs.js';
import { isPacked, unpack, wantsPassword } from './unpack.js';
import { openServer } from './server.js';
import { openAbout, startAbout } from './about.js';
import { dockerChip, dockerEvent, dockerLook, openDocker, startDocker, toggleDocker } from './docker.js';
import { gitChip, gitLook, gitMark, openGit, startGit, toggleGit } from './git.js';
import { openGlass, paintGlass, startGlass } from './glass.js';
import { lanChip, lanEvent, openLan, share, startLan } from './lan.js';
import { hidePanel, panelButton, startPanel } from './panel.js';
import { baseName, parentOf as folderOf, setPlatform } from './paths.js';
import { ask, clearToast, closeLayer, isLooking, isOpen, look, menu, showError, showProblems, toast } from './dialogs.js';

const { t } = i18n;
const settings = { language: 'fa', theme: 'auto', view: 'tiles', hidden: false, sort: 'name', desc: false };
try {
  Object.assign(settings, JSON.parse(localStorage.getItem('pro-file') ?? '{}'));
} catch { /* Broken settings are the same as none. */ }
const save = () => localStorage.setItem('pro-file', JSON.stringify(settings));

let home = '/';
let platform = 'linux';
const tabs = [];
let tab; // The one being shown.
let grids = []; // One, or one per column.
let otherStale = false; // Changed while something was dragged or typed.
let live; // The grid that has the keyboard.
let spot; // Where the shown tab is drawn.
let other = null; // The second pane: { tab, grids, live, spot }
let shelf = { paths: [], cut: false }; // What the system clipboard held when last seen.
let searchId = 0;

const mac = () => platform === 'macos';
const command = e => (mac() ? e.metaKey : e.ctrlKey);

const guard = run => async (...input) => {
  clearToast(); // Its Undo button would now undo something else.
  try {
    return await run(...input);
  } catch (error) {
    showError(error);
  }
};

/* ---------- tabs and going places ---------- */

const newState = path => ({ path, data: null, selection: new Set(), anchor: null, cursor: null, scroll: 0 });

function openTab(path, show = true) {
  const next = { view: settings.view, history: [newState(path)], at: 0, columns: [], search: null };
  tabs.push(next);
  if (show) showTab(next);
  else drawTabs();
}

const here = () => tab.history[tab.at];
const isTrash = () => here().path === TRASH;
/** The trash and the tagged files are lists, not folders one can put things in. */
const isList = path => path === TRASH || path.startsWith(TAG);
const noFolder = () => isList(here().path);

function showTab(next) {
  if (other?.tab === next) return changeSide();
  remember();
  tab = next;
  cancelSearch();
  load();
}

function closeTab(old) {
  if (tabs.length === 1) return appWindow.close();
  if (other && (old === other.tab || old === tab)) toggleTwo();
  const i = tabs.indexOf(old);
  tabs.splice(i, 1);
  if (old === tab) {
    tab = null;
    showTab(tabs[Math.min(i, tabs.length - 1)]);
  } else drawTabs();
}

/** Keeps the scroll position for when we come back. */
function remember() {
  if (tab && live) here().scroll = live.scroller.scrollTop;
}

function go(path, newTab = false) {
  if (newTab) return openTab(path);
  if (path === here().path && !tab.search) return load();
  remember();
  cancelSearch();
  tab.history.splice(tab.at + 1);
  tab.history.push(newState(path));
  tab.at++;
  return load();
}

function travel(step) {
  if (!tab.history[tab.at + step]) return;
  remember();
  cancelSearch();
  tab.at += step;
  load();
}

const parentOf = data => data?.crumbs.at(-2)?.path;

function goUp() {
  const from = here().path;
  const up = parentOf(here().data);
  if (!up) return;
  go(up).then(() => select([from], from));
}

/* ---------- loading ---------- */

let loading = 0;
let latest;

/** Ends when the newest load has ended, so callers always see fresh files. */
function load(options) {
  latest = loadNow(options);
  return latest;
}

/** Drawing now would take away what the hand is doing. */
const busy = () => held || $('.rename') || $('#ghost') || $('.band');

/** Between pressing and releasing the button. A click on something that was
 * replaced meanwhile would be lost. */
let held = false;
let letGo = [];
const handUp = () => setTimeout(() => { // After the click event.
  held = false;
  for (const go of letGo.splice(0)) go();
});
function watchHand() {
  addEventListener('pointerdown', () => { held = true; }, true);
  addEventListener('pointerup', handUp, true);
  addEventListener('pointercancel', handUp, true);
  addEventListener('blur', handUp);
}
/** While dragging, folders must still open under the pointer. */
const handFree = () => (held && !$('#ghost') ? new Promise(done => { letGo.push(done); }) : null);

async function read(path) {
  if (path.startsWith(TAG)) {
    const color = path.slice(TAG.length);
    return { path, crumbs: [{ name: tagName(color), path }], items: await call('tagged', { color }), free: null };
  }
  if (path !== TRASH) return call('list', { path });
  const list = await call('trash_list');
  const items = list.map(i => ({ path: i.id, name: i.name, kind: 'file', link: null, size: null, time: i.time, hidden: false, from: i.from }));
  return { path: TRASH, crumbs: [{ name: t('trash'), path: TRASH }], items, free: null };
}

/** A load that is not the newest any more. If its folder is now on the quiet side, it is read there. */
function overtaken(by) {
  if (by === other?.tab) loadOther();
  return latest;
}

async function loadNow({ quiet = false } = {}) {
  const mine = ++loading;
  const state = here();
  const wanted = tab;
  wanted.stale = true; // Until what is read now has been drawn.
  try {
    const data = await read(state.path);
    await handFree();
    if (mine !== loading || wanted !== tab) return overtaken(wanted);
    // Typing a name is never cut off, not even by a reload that was asked for.
    if (busy() && (quiet || (state.data && $('.rename')))) return reloadSoon();
    state.data = data;
    if (tab.view === 'cols' && !noFolder()) await loadColumns();
    if (mine !== loading || wanted !== tab) return overtaken(wanted);
  } catch (error) {
    if (mine !== loading) return overtaken(wanted);
    // A folder that vanished while we looked at it: show the closest one left.
    if (error.code === 'not-found' && parentOf(state.data)) {
      tab.history[tab.at] = newState(parentOf(state.data));
      return load();
    }
    if (!quiet) showError(error);
    state.data ??= { path: state.path, crumbs: [{ name: state.path, path: state.path }], items: [], free: null };
  }
  const known = new Set(state.data.items.map(i => i.path));
  if (tab.view !== 'cols') state.selection = new Set([...state.selection].filter(p => known.has(p)));
  watch();
  if (live?.shows === state) remember();
  draw();
  tab.stale = false;
  noteRecent(state.path);
  readGit(state, quiet);
}

/** The folders a tab shows right now. */
const shownIn = one => (one.view === 'cols' && one.columns.length ? one.columns.map(c => c.path) : [one.history[one.at].path]);

function watch() {
  const paths = new Set([tab, other?.tab].filter(Boolean).flatMap(shownIn));
  for (const path of paths) if (isList(path)) paths.delete(path);
  call('watch', { paths: [...paths] }).catch(() => {});
}

/** Column view: every folder from the first column down to the current one. */
async function loadColumns(own = tab) {
  const { data } = own.history[own.at];
  const first = own.columns[0]?.path;
  let start = data.crumbs.findIndex(c => c.path === first);
  if (start < 0) start = Math.max(0, data.crumbs.length - 2);
  own.columns = await Promise.all(data.crumbs.slice(start).map(async (crumb, i, all) => ({
    path: crumb.path,
    next: all[i + 1]?.path,
    data: i === all.length - 1 ? data : await call('list', { path: crumb.path }),
  })));
}

/* ---------- drawing ---------- */

const compare = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
const SORTS = {
  name: null, // Rust already sorted by name, with proper Persian order.
  time: (a, b) => b.time - a.time,
  size: (a, b) => b.size - a.size,
  kind: (a, b) => compare(kindOf(a), kindOf(b)) || compare(extension(a.name), extension(b.name)),
};

function visible(items) {
  const { asked } = here();
  const shown = settings.hidden ? [...items] : items.filter(i => !i.hidden || asked?.has(i.path));
  if (SORTS[settings.sort]) shown.sort(SORTS[settings.sort]);
  if (settings.desc) shown.reverse();
  // Folders first, as on Windows and Linux. The sort is stable.
  return shown.sort((a, b) => (b.kind === 'dir') - (a.kind === 'dir'));
}

/** What a grid asks about its files. Each belongs to one tab, shown on either side. */
const hostOf = own => {
  const state = () => own.history[own.at];
  return {
    isSelected: item => state().selection.has(item.path) || (own.view === 'cols' && own.columns.some(c => c.next === item.path)),
    isCut: item => shelf.cut && shelf.paths.includes(item.path),
    thumbs: () => state().path !== TRASH,
    covers: () => settings.covers,
    badge: item => gitMark(item) ?? gitBadge(state().git?.[item.path]),
    cursor: grid => (state().cursor ? grid.items.findIndex(i => i.path === state().cursor) : -1),
    resized: hitAim,
  };
};

function gitBadge(state) {
  if (!state) return null;
  const { changed, ahead, branch } = state;
  if (settings.git === false) return null;
  if (changed) return { kind: 'changed', title: t('g-changed', { n: changed, branch }) };
  if (ahead) return { kind: 'ahead', text: `↑${i18n.num(ahead)}`, title: t('g-ahead', { n: ahead, branch }) };
  if (ahead == null) return { kind: 'ahead', text: '↑', title: t('g-alone', { branch }) };
  return null;
}

/** Asks Git after the folder is shown, and not again for every small change. */
async function readGit(state, quiet) {
  if (noFolder()) {
    dockerLook(null);
    return gitLook(null);
  }
  if (quiet && performance.now() - (state.gitAt ?? -1e9) < 5000) {
    // Not lost, only later: the last change of a series counts too.
    state.gitLater ??= setTimeout(() => { state.gitLater = null; if (state === here()) readGit(state); }, 5000);
    return;
  }
  state.gitAt = performance.now();
  dockerLook(state.path);
  gitLook(state.path);
  if (settings.git === false) return;
  const found = await call('look_git', { path: state.path }).catch(() => null);
  if (!found) return;
  state.git = found;
  if (state === here()) for (const grid of grids) grid.refresh();
}

function draw() {
  if (other) markSides();
  drawBar();
  drawTabs();
  redrawSidebar();
  drawContent();
  drawStatus();
  hitAim();
}

const redrawSidebar = () => drawSidebar(here().path, { go, redraw: redrawSidebar, health: openHealth, more: diskMenu, connect: connectServer, tagMenu, newTag: () => makeTag() });

const connectServer = () => openServer(async path => {
  await refreshDisks();
  if (path) go(path);
  else redrawSidebar();
});

/** Makes a tag, and paints the files with it that were meant. */
async function makeTag(paths) {
  const tag = await editTag();
  if (!tag) return;
  if (paths) await paint(tag, true, paths);
  redrawSidebar();
}

function tagMenu(event, tag) {
  event.preventDefault();
  const changed = () => { load(); loadOther(); };
  menu(event.clientX, event.clientY, [
    { icon: 'documents', label: t('open'), run: () => go(TAG + tag) },
    { icon: 'tab', label: t('openTab'), run: () => openTab(TAG + tag) },
    isOwn(tag) && null,
    isOwn(tag) && { icon: 'pencil', label: t('tag-edit'), run: async () => { if (await editTag(tag)) changed(); } },
    isOwn(tag) && { icon: 'trash', label: t('tag-forget'), run: async () => {
      if (!await forgetTag(tag)) return;
      if (here().path === TAG + tag) go(home);
      else changed();
    } },
  ].filter(entry => entry === null || entry));
}

function diskMenu(event, disk, eject) {
  event.preventDefault();
  menu(event.clientX, event.clientY, [
    { icon: 'documents', label: t('open'), run: () => go(disk.path) },
    { icon: 'tab', label: t('openTab'), run: () => openTab(disk.path) },
    disk.device && { icon: 'pulse', label: t('health'), run: () => openHealth(disk.device) },
    eject && null,
    eject && { icon: 'eject', label: t('eject'), run: () => eject() },
  ].filter(entry => entry === null || entry));
}

/** The root of a disk has no name of its own. */
const crumbName = crumb => (crumb.path === '/' ? t('root') : crumb.name);

/* ---------- two panes ---------- */

let quietDraw = false;

/** Trades the two sides, so that everything else works on the other one. */
function trade() {
  const mine = { tab, grids, live, spot };
  ({ tab, grids, live, spot } = other);
  other = mine;
}

function drawOther() {
  if (!other?.tab.history[other.tab.at].data) return;
  trade();
  if (live) here().scroll = live.scroller.scrollTop;
  quietDraw = true;
  try {
    drawContent();
  } finally {
    quietDraw = false;
    trade();
  }
}

/** Reads the other side again, without taking the keyboard to it. */
async function loadOther() {
  const side = other?.tab;
  if (!side) return;
  const state = side.history[side.at];
  side.stale = true;
  try {
    const data = await read(state.path);
    if (side !== other?.tab || state !== side.history[side.at]) return;
    if (busy()) {
      otherStale = true;
      return reloadSoon();
    }
    state.data = data;
    if (side.view === 'cols' && !isList(state.path)) await loadColumns(side);
    if (side !== other?.tab) return;
    const known = new Set(data.items.map(i => i.path));
    if (side.view !== 'cols') state.selection = new Set([...state.selection].filter(p => known.has(p)));
  } catch (error) {
    // It vanished, or its disk did: show something that exists.
    if (side !== other?.tab) return;
    if (state.path === home) return showError(error);
    side.history = [newState(home)];
    side.at = 0;
    side.columns = [];
    return loadOther();
  }
  markSides();
  drawTabs();
  drawOther();
  side.stale = false;
}

/** The keyboard, the bar and every command go to the other side. */
function changeSide() {
  if (!other) return;
  remember();
  clearTimeout(searchTimer);
  const unfinished = !here().data || (tab.search && !tab.search.done);
  if (unfinished) cancelSearch(); // Its results would arrive on the wrong side.
  trade();
  other.spot.classList.remove('live');
  spot.classList.add('live');
  markSides();
  loading++; // A load that is still running was for the other side,
  latest = null; // and must not wait for itself.
  watch();
  if (!here().data || tab.stale) load();
  else {
    drawBar();
    drawTabs();
    redrawSidebar();
    drawStatus();
    live?.scroller.focus();
    readGit(here(), true);
  }
  if (unfinished) loadOther();
}

/** Files dropped on the empty part of the other side go to its folder. */
function markSides() {
  delete spot.dataset.drop;
  const { path } = other.tab.history[other.tab.at];
  if (isList(path)) delete other.spot.dataset.drop;
  else other.spot.dataset.drop = path;
}

function toggleTwo() {
  const content = $('#content');
  remember();
  if (other) {
    for (const grid of other.grids) grid.destroy();
    other = null;
    spot = content;
    content.classList.remove('two');
  } else {
    const next = tabs[tabs.indexOf(tab) + 1] ?? tabs.find(one => one !== tab);
    if (!next) openTab(noFolder() ? home : here().path, false);
    const sides = [el('section.side.live'), el('section.side')];
    for (const side of sides) side.addEventListener('pointerdown', () => { if (other?.spot === side) changeSide(); }, true);
    content.classList.remove('live');
    content.classList.add('two');
    content.replaceChildren(...sides);
    other = { tab: next ?? tabs.at(-1), grids: [], live: null, spot: sides[1] };
    spot = sides[0];
    loadOther();
  }
  settings.two = !!other;
  save();
  watch();
  // Otherwise the load that is running draws it.
  if (here().data) draw();
}

/** To the folder on the other side. */
function toOther(copy) {
  const to = other?.tab.history[other.tab.at].path;
  const paths = selected().map(i => i.path);
  if (to && paths.length && !isList(to) && !isTrash()) transfer(paths, to, copy);
}

function drawContent() {
  for (const grid of grids) grid.destroy();
  grids = [];
  const state = here();
  const columns = tab.view === 'cols' && !tab.search && !noFolder();
  const content = spot;
  if (columns) {
    const strip = el('div.columns');
    for (const column of tab.columns) {
      const grid = addGrid('simple', visible(column.data.items), column.path);
      strip.append(el('div.pane', { 'data-drop': column.path }, grid.scroller));
    }
    content.replaceChildren(strip);
    live = grids.at(-1);
    strip.scrollLeft = document.documentElement.dir === 'rtl' ? -strip.scrollWidth : strip.scrollWidth;
  } else {
    const mode = tab.view === 'tiles' && !isTrash() ? 'tiles' : 'list';
    const items = tab.search ? visible(tab.search.items) : visible(state.data.items);
    live = addGrid(mode, items, state.path);
    const pane = el('div.pane', {}, mode === 'list' && headRow(), live.scroller);
    content.replaceChildren(pane);
    if (!items.length) pane.append(emptyNote());
  }
  if (!quietDraw) content.classList.add('live');
  for (const grid of grids) {
    grid.layout();
    const at = grid.items.findIndex(i => grid.host.isSelected(i));
    if (columns && at >= 0) grid.reveal(at);
  }
  live.shows = state;
  live.scroller.scrollTop = state.scroll;
  live.draw();
  if (!quietDraw && !isOpen() && !/^(INPUT)$/.test(document.activeElement?.tagName)) live.scroller.focus();
}

let clicked = {}; // The last file that was clicked, and when.

function addGrid(mode, items, path) {
  const grid = new Grid(mode, hostOf(tab));
  grid.path = path;
  grid.setItems(items);
  grid.scroller.addEventListener('pointerdown', e => press(e, grid));
  grid.scroller.addEventListener('click', e => {
    if (e.target.closest('.rename') || command(e) || e.shiftKey) return;
    // The cell that was pressed may have been drawn again since.
    const cell = document.elementFromPoint(e.clientX, e.clientY)?.closest('.cell');
    const item = cell && grid.sheet.contains(cell) ? grid.items[cell.dataset.i] : null;
    // The browser forgets the first click when the list is drawn again, so it is remembered here.
    const twice = item && clicked.path === item.path && e.timeStamp - clicked.at < 500;
    clicked = twice || !item ? {} : { path: item.path, at: e.timeStamp };
    if (twice) openItem(item);
  });
  grid.scroller.addEventListener('contextmenu', e => contextMenu(e, grid));
  grids.push(grid);
  return grid;
}

function emptyNote() {
  if (tab.search) return el('div.empty', {}, tab.search.done ? t('nothingFound') : t('searching', { n: 0 }));
  return el('div.empty', {}, t(isTrash() ? 'trashEmpty' : noFolder() ? 'noTagged' : 'emptyFolder'));
}

function sortBy(key, desc = false) {
  Object.assign(settings, { sort: key, desc });
  save();
  drawContent();
  drawOther();
}

function sortMenu(x, y) {
  menu(x, y, [
    ...['name', 'time', 'size', 'kind'].map(key => ({ label: t(`sort-${key}`), on: settings.sort === key, run: () => sortBy(key) })),
    null,
    { label: t('sort-desc'), on: settings.desc, run: () => sortBy(settings.sort, !settings.desc) },
  ]);
}

/** Where a menu opens that belongs to a button. */
function below(button) {
  const box = button.getBoundingClientRect();
  return [document.documentElement.dir === 'rtl' ? box.right : box.left, box.bottom + 4];
}

function headRow() {
  const column = (key, cls) => {
    const on = settings.sort === key;
    return el(`button.${cls}${on ? '.on' : ''}${on && settings.desc ? '.desc' : ''}`, { onclick: () => sortBy(key, on && !settings.desc) },
      t(key), on && glyph('sort'));
  };
  return el('div.head-row', {}, column('name', 'c-name'), column('time', 'c-time'), column('size', 'c-size'), column('kind', 'c-kind'));
}

function drawTabs() {
  $('#tabs').classList.toggle('many', tabs.length > 1);
  $('#tabs').replaceChildren(...tabs.map(one => {
    const state = one.history[one.at];
    const name = state.data ? crumbName(state.data.crumbs.at(-1)) : '';
    return el('div.tab' + (one === tab ? '.on' : one === other?.tab ? '.beside' : ''), {
      role: 'tab', 'aria-selected': String(one === tab), 'data-tab': tabs.indexOf(one), 'data-drop': isList(state.path) ? null : state.path,
      onclick: () => one !== tab && showTab(one),
      onauxclick: e => e.button === 1 && closeTab(one),
    }, el('span', { dir: 'auto' }, name), el('button', { title: t('closeTab'), onclick: e => { e.stopPropagation(); closeTab(one); } }, glyph('close')));
  }));
}

function drawBar() {
  const tool = (icon, label, run, off = false, on = false, flip = false) =>
    el('button.tool' + (on ? '.on' : ''), { title: label, 'aria-label': label, disabled: off, onclick: run, 'data-icon': icon }, glyph(icon, flip ? 'flip' : ''));
  const data = here().data;
  const crumbs = el('div', { id: 'crumbs', dir: i18n.language() === 'fa' ? 'rtl' : 'ltr' });
  const shown = data.crumbs.slice(-4);
  shown.forEach((crumb, i) => {
    if (i) crumbs.append(glyph('forward', 'flip'));
    crumbs.append(el('button', { dir: 'auto', title: crumbName(crumb), 'data-drop': isList(crumb.path) ? null : crumb.path, onclick: () => go(crumb.path) }, crumbName(crumb)));
  });
  crumbs.append(el('i', { onclick: editAddress }));
  const search = el('input.field', { id: 'search', type: 'search', placeholder: t('search'), 'aria-label': t('search'), dir: 'auto', value: tab.search?.text ?? '', disabled: noFolder() });
  search.addEventListener('input', () => startSearch(search.value));
  search.addEventListener('keydown', e => {
    if (e.key === 'Escape') { e.stopPropagation(); search.value = ''; startSearch(''); live.scroller.focus(); }
    if (e.key === 'ArrowDown' || e.key === 'Enter') { e.preventDefault(); live.scroller.focus(); if (live.items.length) moveTo(0); }
  });
  const views = el('div.seg', {}, ['tiles', 'list', 'cols'].map(v => tool(v, t(v), () => setView(v), isTrash(), tab.view === v)));
  const searching = document.activeElement?.id === 'search';
  const caret = searching ? document.activeElement.selectionStart : 0;
  $('#bar').replaceChildren(
    tool('back', t('back'), () => travel(-1), tab.at === 0, false, true),
    tool('forward', t('forward'), () => travel(1), tab.at === tab.history.length - 1, false, true),
    tool('up', t('up'), goUp, !parentOf(data)),
    crumbs, views,
    tool('order', t('sort'), e => sortMenu(...below(e.currentTarget)), noFolder() && !data.items.length),
    isTrash() ? tool('trash', t('emptyTrash'), emptyTrash, !data.items.length) : tool('plus', t('newFolder'), newFolder, noFolder()),
    tool('gear', t('options'), e => optionsMenu(e.currentTarget)),
    search, panelButton(),
  );
  if (searching) {
    search.focus();
    search.setSelectionRange(caret, caret);
  }
}

async function showInFolder(path) {
  await go(folderOf(path));
  select([path], path);
}

function drawStatus() {
  const state = here();
  const total = live.items.length;
  const chosen = state.selection.size;
  let left = chosen ? t('selected', { n: chosen, all: total }) : t('items', { n: total });
  if (chosen) {
    const bytes = selected().reduce((sum, i) => sum + (i.kind === 'file' ? i.size ?? 0 : 0), 0);
    if (bytes) left += i18n.language() === 'fa' ? `، ${i18n.size(bytes)}` : `, ${i18n.size(bytes)}`;
  } else if (tab.search) {
    left = tab.search.done ? t(tab.search.limited ? 'limited' : 'found', { n: total }) : t('searching', { n: total });
  }
  const right = tab.search ? t('searchNote') : state.data.free != null ? t('free', { size: i18n.size(state.data.free) }) : '';
  $('#status').replaceChildren(el('span', {}, left), gitChip() ?? '', dockerChip() ?? '', lanChip() || '', el('span', {}, right));
}

function setView(view) {
  tab.view = settings.view = view;
  tab.columns = [];
  save();
  live.shows = null; // The old place means nothing in the new view.
  here().scroll = 0;
  load();
}

function editAddress() {
  if (noFolder()) return;
  const input = el('input.field', { id: 'address', value: here().path, spellcheck: false });
  $('#crumbs').replaceWith(input);
  input.select();
  input.focus();
  let done = false;
  const finish = () => { if (!done) { done = true; drawBar(); live.scroller.focus(); } };
  onLeave(input, finish);
  input.addEventListener('keydown', async e => {
    e.stopPropagation();
    if (e.key === 'Escape') finish();
    if (e.key !== 'Enter') return;
    let path = input.value.trim();
    if (path === '~' || path.startsWith('~/')) path = home + path.slice(1);
    if (path.length > 1) path = path.replace(/\/+$/, '');
    try {
      await call('list', { path });
      done = true;
      go(path);
    } catch (error) {
      showError(error);
    }
  });
}

/* ---------- selection ---------- */

const allShown = () => (tab.view === 'cols' ? grids.flatMap(g => g.items) : live.items);
const selected = () => {
  const { selection } = here();
  return allShown().filter(i => selection.has(i.path));
};

function selectionChanged() {
  for (const grid of grids) grid.refresh();
  drawStatus();
  if (isLooking()) {
    const [first] = selected();
    if (first) look(first);
  }
}

function select(paths, cursor = paths[0], middle = false) {
  const state = here();
  state.selection = new Set(paths);
  state.anchor = state.cursor = cursor ?? null;
  const i = live.items.findIndex(item => item.path === cursor);
  if (i >= 0) live.reveal(i, middle);
  selectionChanged();
}

function selectRange(to) {
  const state = here();
  const from = Math.max(0, live.items.findIndex(i => i.path === state.anchor));
  const [a, b] = from < to ? [from, to] : [to, from];
  state.selection = new Set(live.items.slice(a, b + 1).map(i => i.path));
  state.cursor = live.items[to].path;
  selectionChanged();
}

function moveTo(i, extend = false) {
  if (!live.items.length) return;
  i = Math.max(0, Math.min(live.items.length - 1, i));
  live.reveal(i);
  if (extend) selectRange(i);
  else select([live.items[i].path]);
}

const cellAt = event => event.target.closest?.('.cell');
const itemAt = (event, grid) => {
  const cell = cellAt(event);
  return cell && grid.items[cell.dataset.i];
};

function press(event, grid) {
  if (event.target.closest('.rename')) return;
  // The scroll bar is part of the scroller but not of the sheet.
  const box = grid.scroller.getBoundingClientRect();
  const onBar = document.documentElement.dir === 'rtl'
    ? event.clientX < box.right - grid.scroller.clientWidth
    : event.clientX > box.left + grid.scroller.clientWidth;
  if (onBar) return;
  live = grid;
  grid.scroller.focus();
  const state = here();
  const item = itemAt(event, grid);
  if (event.button === 1 && item?.kind === 'dir') { event.preventDefault(); return openTab(item.path, false); }
  if (event.button !== 0) return;
  if (!item) return band(event, grid);
  const index = Number(cellAt(event).dataset.i);
  if (event.shiftKey && state.anchor) selectRange(index);
  else if (command(event)) {
    state.selection.has(item.path) ? state.selection.delete(item.path) : state.selection.add(item.path);
    state.anchor = state.cursor = item.path;
    selectionChanged();
  } else if (!state.selection.has(item.path)) select([item.path]);
  if (!isTrash()) drag(event, grid, item);
}

/** Rubber band. */
function band(event, grid) {
  const state = here();
  const keep = command(event) || event.shiftKey ? new Set(state.selection) : new Set();
  const start = grid.point(event);
  const box = el('div.band');
  let last = event;
  let timer;
  state.selection = new Set(keep);
  selectionChanged();
  if (tab.view === 'cols' && grid.path !== here().path) return void go(grid.path);
  const paint = () => {
    const end = grid.point(last);
    if (!box.isConnected && Math.hypot(end.x - start.x, end.y - start.y) < 5) return;
    if (!box.isConnected) grid.sheet.append(box);
    box.style.insetInlineStart = `${Math.min(start.x, end.x)}px`;
    box.style.top = `${Math.max(0, Math.min(start.y, end.y))}px`;
    box.style.width = `${Math.abs(end.x - start.x)}px`;
    box.style.height = `${Math.abs(end.y - start.y)}px`;
    state.selection = new Set([...keep, ...grid.within(start, end).map(i => grid.items[i].path)]);
    selectionChanged();
  };
  const scroll = () => {
    const view = grid.scroller.getBoundingClientRect();
    const push = last.clientY < view.top ? last.clientY - view.top : last.clientY > view.bottom ? last.clientY - view.bottom : 0;
    if (push) { grid.scroller.scrollTop += push / 3; paint(); }
  };
  timer = setInterval(scroll, 30);
  follow(e => { last = e; paint(); }, () => { clearInterval(timer); box.remove(); });
}

/** Calls `move` until the button is released, then `end(event)`. Escape ends with null. */
function follow(move, end) {
  const stop = event => {
    removeEventListener('pointermove', move);
    removeEventListener('pointerup', stop);
    removeEventListener('pointercancel', cancel);
    removeEventListener('keydown', key, true);
    end(event);
  };
  const cancel = () => stop(null);
  const key = e => { if (e.key === 'Escape') { e.stopPropagation(); cancel(); } };
  addEventListener('pointermove', move);
  addEventListener('pointerup', stop);
  addEventListener('pointercancel', cancel);
  addEventListener('keydown', key, true);
  return cancel;
}

/* ---------- drag and drop ---------- */

/** What lies under the pointer and takes files: { node, path }. */
function dropPlace(x, y, paths) {
  const under = document.elementFromPoint(x, y);
  const cell = under?.closest('.cell');
  if (cell) {
    const owner = [...grids, ...other?.grids ?? []].find(g => g.sheet.contains(cell));
    const over = owner?.items[cell.dataset.i];
    if (over?.kind === 'dir' && !paths.includes(over.path)) return { node: cell, path: over.path };
  }
  const place = under?.closest('[data-drop],[data-trash]');
  return place && { node: place, path: place.dataset.drop ?? TRASH };
}

/** The place that is marked while something is dragged over it. */
const target = {
  now: null,
  set(next) {
    if (next?.node === this.now?.node) return;
    this.clear();
    if (!next) return;
    this.now = next;
    next.node.classList.add('drop');
    // Holding over a folder opens it, as on macOS.
    if (next.path !== TRASH && next.path !== here().path && !other?.spot.contains(next.node)) {
      this.spring = setTimeout(() => { this.clear(); go(next.path); }, 1100);
    }
  },
  clear() {
    clearTimeout(this.spring);
    this.now?.node.classList.remove('drop');
    this.now = null;
  },
};

function drag(event, grid, item) {
  const [x, y] = [event.clientX, event.clientY];
  const wasOnly = here().selection.size > 1 && here().selection.has(item.path);
  let ghost, paths;
  const leave = () => {
    if (!ghost) return;
    cancel();
    sendOut(paths);
  };
  const cancel = follow(e => {
    if (!ghost) {
      if (Math.hypot(e.clientX - x, e.clientY - y) < 6) return;
      paths = [...here().selection];
      ghost = el('div', { id: 'ghost' }, paths.length > 1 ? t('items', { n: paths.length }) : item.name);
      document.body.append(ghost);
    }
    if (e.clientX < 0 || e.clientY < 0 || e.clientX >= innerWidth || e.clientY >= innerHeight) return leave();
    ghost.style.left = `${e.clientX + 12}px`;
    ghost.style.top = `${e.clientY + 10}px`;
    target.set(dropPlace(e.clientX, e.clientY, paths));
  }, e => {
    removeEventListener('blur', leave);
    const drop = target.now;
    target.clear();
    if (!ghost) {
      // A plain click on one of several selected files selects only that one.
      if (e && wasOnly && !command(e) && !e.shiftKey) select([item.path]);
      // In column view a click opens the folder in the next column.
      if (e && tab.view === 'cols' && !tab.search && !command(e) && !e.shiftKey) openColumn(grid, item);
      return;
    }
    ghost.remove();
    if (e && drop) dropOwn(paths, drop.path, e);
  });
  // Switching to another window with the keyboard, the button still down.
  addEventListener('blur', leave);
}

function dropOwn(paths, to, keys = {}) {
  if (to === TRASH) return trash(paths);
  // Another disk copies, the same disk moves; Ctrl and Shift decide otherwise.
  const sameDisk = diskOf(paths[0])?.path === diskOf(to)?.path;
  transfer(paths, to, keys.shiftKey ? false : keys.ctrlKey || keys.altKey || !sameDisk);
}

/* ---------- drag to and from other programs ---------- */

let outgoing = null; // Our own files, while the system drags them.

async function sendOut(paths) {
  outgoing = paths;
  handUp(); // The system keeps the release of the button to itself.
  await dragOut(paths).catch(showError);
  // The drop into our own window can be told a moment later than the end.
  setTimeout(() => { if (outgoing === paths) outgoing = null; }, 500);
}

let incoming = [];

function dragIn({ type, paths, x, y }) {
  if (type === 'leave') return target.clear();
  if (paths) incoming = paths.filter(path => !/^[a-z-]{2,}:\//i.test(path)); // Not web addresses.
  if (isOpen() || !incoming.length) return target.clear();
  const own = outgoing?.length === incoming.length && outgoing.every(path => incoming.includes(path));
  let to = dropPlace(x, y, incoming);
  if (to?.path === TRASH && !own) to = null;
  target.set(to);
  if (type !== 'drop') return;
  target.clear();
  const folder = to?.path ?? (noFolder() || document.elementFromPoint(x, y)?.closest('#side') ? null : here().path);
  if (!folder) return;
  if (own) return folderOf(incoming[0]) !== folder && dropOwn(incoming, folder);
  transfer(incoming, folder, true);
}

async function openColumn(grid, item) {
  if (item.kind === 'dir') {
    if (here().path !== item.path) await go(item.path);
  } else if (here().path !== grid.path) {
    await go(grid.path);
    select([item.path]);
  }
}

/* ---------- doing things ---------- */

const openItem = guard(async item => {
  if (isTrash()) return restore([item]);
  if (item.kind === 'dir') return go(item.path);
  await call('open', { path: item.path });
});

const transfer = guard(async (paths, to, copy) => {
  const { names } = await call('conflicts', { paths, to });
  let choice = 'keep';
  if (names.length) {
    choice = await ask({
      title: names.length === 1 ? t('conflictOne', { name: names[0] }) : t('conflictMany', { n: names.length }),
      text: t('conflictText'),
      list: names.length > 1 ? names : [],
      buttons: [
        { label: t('cancel'), value: null },
        { label: t('skip'), value: 'skip' },
        { label: t('replace'), value: 'replace' },
        { label: t('keepBoth'), value: 'keep', style: 'main' },
      ],
    });
    if (!choice) return;
  }
  await call('transfer', { paths, to, copy, on_conflict: choice });
});

/** One colour, on or off, for everything selected. */
const paint = guard(async (color, on, paths = selected().map(i => i.path)) => {
  await call('tag', { paths, color, on });
  await load();
  loadOther();
});

function seeShelf(held) {
  if (held.cut === shelf.cut && held.paths.join('\n') === shelf.paths.join('\n')) return;
  shelf = held;
  for (const grid of [...grids, ...other?.grids ?? []]) grid.refresh();
}

/** Other programs change the clipboard too. */
const checkShelf = async () => seeShelf(await clipboard.read().catch(() => shelf));

function toClipboard(cut) {
  const paths = selected().map(i => i.path);
  if (!paths.length || isTrash()) return;
  seeShelf({ paths, cut });
  clipboard.write({ paths, cut }).catch(showError);
}

const paste = guard(async () => {
  if (noFolder()) return;
  const to = here().path;
  await checkShelf();
  const { paths, cut } = shelf;
  if (!paths.length) return;
  if (cut) {
    seeShelf({ paths: [], cut: false });
    await clipboard.write(shelf);
  }
  transfer(paths, to, !cut);
});

const trash = guard(async (paths = selected().map(i => i.path)) => {
  if (!paths.length) return;
  if (isTrash()) return purge(selected());
  try {
    const { can_undo } = await call('trash', { paths });
    toast(t('trashed', { n: paths.length }), can_undo ? { label: t('undo'), run: undo } : null);
  } catch (error) {
    if (error.code !== 'no-trash') throw error;
    await deleteNow(paths);
  }
  await load();
});

const deleteNow = guard(async (paths = selected().map(i => i.path)) => {
  if (!paths.length) return;
  if (isTrash()) return purge(selected());
  const sure = await ask({
    title: t('deleteTitle', { n: paths.length }), text: t('deleteText'),
    buttons: [{ label: t('cancel'), value: false }, { label: t('deleteDo'), value: true, style: 'danger' }],
  });
  if (!sure) return;
  await call('delete', { paths });
  await load();
});

const purge = guard(async items => {
  if (!items.length) return;
  const sure = await ask({
    title: t('deleteTitle', { n: items.length }), text: t('deleteText'),
    buttons: [{ label: t('cancel'), value: false }, { label: t('deleteDo'), value: true, style: 'danger' }],
  });
  if (!sure) return;
  await call('trash_purge', { ids: items.map(i => i.path) });
  await load();
});

const emptyTrash = guard(async () => {
  const { items } = here().data;
  const sure = await ask({
    title: t('emptyTitle'), text: t('emptyText', { n: items.length }),
    buttons: [{ label: t('cancel'), value: false }, { label: t('emptyDo'), value: true, style: 'danger' }],
  });
  if (!sure) return;
  await call('trash_purge', { ids: items.map(i => i.path) });
  await load();
});

const restore = guard(async items => {
  await call('trash_restore', { ids: items.map(i => i.path) });
  await load();
});

const undo = guard(async () => {
  const done = await call('undo');
  toast(done ? t(`did-${done.label}`) : t('nothingToUndo'));
  await load();
});

const newFolder = guard(async () => {
  if (noFolder()) return;
  nameNow(await call('new_folder', { path: here().path, name: t('newFolderName') }));
});

/** Selects what was just made and asks for its name. */
async function nameNow(path) {
  await load();
  select([path]);
  rename();
}

const FILES = [['text', 'txt'], ['markdown', 'md'], ['page', 'html'], ['json', 'json'], ['python', 'py'], ['shell', 'sh']];

/** What can be made here: plain files, and the person's own templates. */
const newFileMenu = guard(async (x, y) => {
  if (noFolder()) return;
  const own = await call('templates');
  const make = guard(async (name, from = null) => nameNow(await call('new_file', { path: here().path, name, from })));
  menu(x, y, [
    ...FILES.map(([kind, ending]) => ({ icon: 'file', label: t(`new-${kind}`), keys: `.${ending}`, run: () => make(`${t('newFileName')}.${ending}`) })),
    { icon: 'file', label: t('new-other'), run: () => make(t('newFileName')) },
    own.length > 0 && null,
    ...own.map(item => ({ icon: 'twins', label: item.name, run: () => make(item.name, item.path) })),
  ].filter(entry => entry === null || entry));
});

function rename() {
  const [item] = selected();
  if (!item || here().selection.size !== 1 || isTrash()) return;
  const grid = grids.find(g => g.items.includes(item));
  const index = grid.items.indexOf(item);
  grid.reveal(index);
  const name = grid.cells.get(index).querySelector('.name');
  const input = el('input.rename', { value: item.name, dir: 'auto', spellcheck: false });
  name.replaceWith(input);
  input.focus();
  const dot = item.kind === 'dir' ? -1 : item.name.lastIndexOf('.');
  input.setSelectionRange(0, dot > 0 ? dot : item.name.length);
  let done = false;
  const finish = async keep => {
    if (done) return;
    done = true;
    input.replaceWith(name);
    grid.scroller.focus();
    if (!keep || input.value === item.name) return;
    clearToast();
    try {
      const result = await call('rename', { path: item.path, name: input.value });
      await load();
      select([result.path]);
      if (!result.portable) toast(t('notPortable'), { label: t('undo'), run: undo });
    } catch (error) {
      showError(error);
    }
  };
  onLeave(input, () => finish(true));
  input.addEventListener('keydown', e => {
    e.stopPropagation();
    if (e.key === 'Enter') finish(true);
    if (e.key === 'Escape') finish(false);
  });
}

async function copyPath() {
  const text = (selected().map(i => i.path).join('\n')) || here().path;
  await copyText(text);
  toast(t('pathCopied'));
}

/* ---------- search ---------- */

let searchTimer;

function cancelSearch() {
  clearTimeout(searchTimer);
  if (tab?.search) {
    call('search', { path: here().path, text: '', id: ++searchId }).catch(() => {});
    tab.search = null;
  }
}

function startSearch(text) {
  clearTimeout(searchTimer);
  if (!text.trim()) {
    cancelSearch();
    here().selection = new Set();
    drawContent();
    drawStatus();
    return;
  }
  searchTimer = setTimeout(guard(async () => {
    const mine = { text, id: ++searchId, items: [], done: false };
    tab.search = mine;
    here().selection = new Set();
    drawContent();
    drawStatus();
    const end = await call('search', { path: here().path, text, id: mine.id });
    if (tab.search !== mine) return;
    mine.done = true;
    mine.limited = end.limited;
    drawContent();
    drawStatus();
  }), 180);
}

/* ---------- places visited, and the palette ---------- */

let recent = [];
try {
  recent = JSON.parse(localStorage.getItem('pro-file-recent') ?? '[]').filter(p => typeof p === 'string');
} catch { /* Nothing remembered. */ }

function noteRecent(path) {
  if (isList(path) || path === recent[0]) return;
  recent = [path, ...recent.filter(p => p !== path)].slice(0, 30);
  localStorage.setItem('pro-file-recent', JSON.stringify(recent));
}

function showPalette() {
  const folder = noFolder() ? home : here().path;
  const commands = [
    ['newFolder', newFolder], ['newFile', () => newFileMenu(innerWidth / 2, 120)], ['sort', () => sortMenu(innerWidth / 2, 120)], ['newTab', () => openTab(here().path)], ['backup', openBackups],
    ['space', () => openSpace(folder)], ['leftovers', () => openLeftovers(folder)], ['twins', () => openTwins(folder)],
    ['health', () => openHealth(diskOf(folder)?.device)], ['connect-server', connectServer], ['n-title', openLan], ['glass', openGlass], ['two', toggleTwo], ['git', () => openGit(folder)], ['docker', () => openDocker(folder)], ['about', openAbout], ['covers', toggleCovers], ['as-default', toggleDefault], ['terminal', guard(() => call('terminal', { path: folder }))],
    ['trash', () => go(TRASH)], ['showHidden', toggleHidden], ['undo', undo],
    ['tiles', () => setView('tiles')], ['list', () => setView('list')], ['cols', () => setView('cols')],
    ['light', () => setTheme('light')], ['dark', () => setTheme('dark')], ['auto', () => setTheme('auto')], ['language', switchLanguage],
  ].map(([name, run]) => ({ label: t(name), run }));
  const disks = allDisks().filter(d => d.path).map(d => ({ label: diskName(d), hint: d.path, icon: 'disk', run: () => go(d.path) }));
  const visited = recent.filter(p => p !== here().path).map(p => ({ label: baseName(p) || t('root'), hint: p, icon: 'plus', run: () => go(p) }));
  openPalette([...visited.slice(0, 5), ...commands, ...disks, ...visited.slice(5)], home, go);
}

function setTheme(value) {
  settings.theme = value;
  save();
  applyTheme();
}

function switchLanguage() {
  settings.language = i18n.language() === 'fa' ? 'en' : 'fa';
  save();
  i18n.setLanguage(settings.language);
  drawLights();
  load();
  loadOther();
}

/** Looks which disks are new since the last time. */
let knownDisks = null;
async function watchDisks() {
  await refreshDisks();
  const now = allDisks().map(d => d.path).filter(Boolean);
  const fresh = knownDisks ? now.filter(p => !knownDisks.includes(p)) : [];
  knownDisks = now;
  if (fresh.length) disksArrived(fresh);
  if (!busy()) redrawSidebar();
}

/* ---------- menus and keys ---------- */

const unpackTo = guard(async () => {
  const paths = selected().map(i => i.path);
  const found = await choose({ title: t('u-to'), start: noFolder() ? home : here().path });
  if (found) await unpack(paths, found.path);
});

const key = text => (mac() ? text.replace('Ctrl+', '⌘').replace('Shift+', '⇧') : text);

function contextMenu(event, grid) {
  event.preventDefault();
  live = grid;
  const item = itemAt(event, grid);
  if (item && !here().selection.has(item.path)) select([item.path]);
  if (!item && here().selection.size) select([]);
  const many = here().selection.size > 1;
  let entries;
  if (isTrash()) {
    entries = item
      ? [{ icon: 'undo', label: t('restore'), run: () => restore(selected()) }, null, { icon: 'trash', label: t('deleteNow'), run: () => purge(selected()) }]
      : [{ icon: 'trash', label: t('emptyTrash'), run: emptyTrash, off: !here().data.items.length }];
  } else if (item) {
    const packed = selected().every(isPacked);
    entries = [
      { icon: 'documents', label: t('open'), run: () => openItem(item), keys: 'Enter', off: many },
      { icon: 'tiles', label: t('o-with'), run: () => openWith(event.clientX, event.clientY, selected().map(i => i.path)) },
      packed && { icon: 'archive', label: t('u-here'), run: () => unpack(selected().map(i => i.path)) },
      packed && { icon: 'archive', label: t('u-to'), run: unpackTo },
      item.kind === 'dir' && { icon: 'tab', label: t('openTab'), run: () => openTab(item.path), off: many },
      { icon: 'look', label: t('look'), run: () => look(item), keys: 'Space' },
      { icon: 'info', label: t('info'), run: () => look(item, true), keys: key('Ctrl+I') },
      item.kind === 'dir' && { icon: 'backup', label: t('b-this'), run: () => newBackup(item.path), off: many },
      item.kind === 'dir' && { icon: 'space', label: t('space'), run: () => openSpace(item.path), off: many },
      null,
      { icon: 'cut', label: t('cut'), run: () => toClipboard(true), keys: key('Ctrl+X') },
      { icon: 'twins', label: t('copy'), run: () => toClipboard(false), keys: key('Ctrl+C') },
      { icon: 'add', label: t('duplicate'), run: () => transfer(selected().map(i => i.path), here().path, true), keys: key('Ctrl+D'), off: !!tab.search || noFolder() },
      { icon: 'list', label: t('copyPath'), run: copyPath, keys: key('Ctrl+Shift+C') },
      { icon: 'share', label: t('n-share'), run: () => share(selected().map(i => i.path)) },
      !!other && { icon: 'two', label: t('copyOther'), run: () => toOther(true), keys: 'F6' },
      !!other && { icon: 'two', label: t('moveOther'), run: () => toOther(false), keys: 'Shift+F6' },
      null,
      { icon: 'pencil', label: t('rename'), run: rename, keys: 'F2', off: many },
      { icon: 'trash', label: t('toTrash'), run: () => trash(), keys: 'Delete' },
      null,
      { tags: true, on: item.tags ?? [], run: paint, more: () => makeTag(selected().map(i => i.path)) },
    ].filter(e => e === null || e);
  } else {
    entries = [
      { icon: 'plus', label: t('newFolder'), run: newFolder, keys: key('Ctrl+Shift+N'), off: noFolder() },
      { icon: 'file', label: t('newFile'), run: () => newFileMenu(event.clientX, event.clientY), off: noFolder() },
      { icon: 'paste', label: t('paste'), run: paste, keys: key('Ctrl+V'), off: !shelf.paths.length || noFolder() },
      { icon: 'undo', label: t('undo'), run: undo, keys: key('Ctrl+Z') },
      null,
      { icon: 'order', label: t('sort'), run: () => sortMenu(event.clientX, event.clientY) },
      { icon: 'check', label: t('selectAll'), run: selectAll, keys: key('Ctrl+A') },
      { icon: 'list', label: t('copyPath'), run: copyPath },
      { icon: 'share', label: t('n-here'), run: () => share([here().path]), off: noFolder() },
      { icon: 'terminal', label: t('terminal'), run: guard(() => call('terminal', { path: here().path })), off: noFolder() },
      { icon: 'refresh', label: t('refresh'), run: () => load(), keys: 'F5' },
    ];
  }
  menu(event.clientX, event.clientY, entries);
}

function optionsMenu(button) {
  const theme = (value, icon) => ({ icon, label: t(value), on: settings.theme === value, run: () => setTheme(value) });
  menu(...below(button), [
    { icon: 'eye', label: t('showHidden'), on: settings.hidden, keys: key('Ctrl+H'), run: toggleHidden },
    { icon: 'videos', label: t('covers'), on: !!settings.covers, run: toggleCovers },
    { icon: 'tab', label: t('newTab'), keys: key('Ctrl+T'), run: () => openTab(here().path) },
    { icon: 'two', label: t('two'), on: !!other, keys: 'F3', run: toggleTwo },
    { icon: 'undo', label: t('undo'), keys: key('Ctrl+Z'), run: undo },
    { icon: 'find', label: t('palette'), keys: key('Ctrl+K'), run: showPalette },
    null,
    { icon: 'server', label: t('connect-server'), run: connectServer },
    { icon: 'share', label: t('n-title'), run: openLan },
    { icon: 'backup', label: t('backup'), run: openBackups },
    { icon: 'space', label: t('space'), run: () => openSpace(here().path), off: noFolder() },
    { icon: 'broom', label: t('leftovers'), run: () => openLeftovers(here().path), off: noFolder() },
    { icon: 'twins', label: t('twins'), run: () => openTwins(here().path), off: noFolder() },
    { icon: 'branch', label: t('git'), run: () => openGit(here().path), off: noFolder() },
    { icon: 'docker', label: t('docker'), run: () => openDocker(noFolder() ? home : here().path) },
    { icon: 'pulse', label: t('health'), run: () => openHealth(diskOf(here().path)?.device), off: noFolder() || !diskOf(here().path)?.device },
    null, theme('auto', 'desktop'), theme('light', 'light'), theme('dark', 'dark'),
    { icon: 'glass', label: t('glass'), on: settings.glass.on, run: openGlass }, null,
    { icon: 'docker', label: t('d-marks'), on: settings.docker !== false, run: () => toggleDocker(noFolder() ? null : here().path) },
    { icon: 'branch', label: t('g-marks'), on: settings.git !== false, run: () => toggleGit(noFolder() ? null : here().path) },
    asDefault.can && { icon: 'home', label: t('as-default'), on: asDefault.on, run: toggleDefault },
    { icon: 'language', label: t('language'), run: switchLanguage },
    { icon: 'info', label: t('about'), run: openAbout },
  ].filter(entry => entry === null || entry));
}

/** Pictures of films and PDFs. Off at first: drawing them costs time. */
const toggleCovers = guard(async () => {
  settings.covers = !settings.covers;
  save();
  drawContent();
  drawOther();
  if (!settings.covers) return;
  const { video, pdf } = await call('covers');
  const missing = [!video && 'ffmpeg', !pdf && 'poppler-utils'].filter(Boolean);
  toast(missing.length ? t('covers-need', { names: `\u2066${missing.join(' ')}\u2069` }) : t('covers-on'));
});

let asDefault = { can: false, on: false }; // Whether the system opens folders here.
const toggleDefault = guard(async () => {
  if (!asDefault.can) return toast(t('e-unsupported'));
  asDefault = await call('default_set', { on: !asDefault.on });
  if (!asDefault.on) return toast(t('default-off'));
  if (!asDefault.waits) return toast(t('default-on'));
  await ask({ title: t('default-on'), text: t('default-waits'), buttons: [{ label: t('ok'), value: true, style: 'main' }] });
});

/** Files that another program wants to show. They stay chosen and in the middle, also
 * when the window gets its size or the file appears a moment later, until the person
 * does something or a few seconds are over. */
let aim = null;
let asked = null; // A wish that came before the window was ready.

function aimAt(paths) {
  const state = here();
  state.asked = new Set(paths); // Shown even if it is a hidden file.
  aim = { state, paths, until: null };
}

function hitAim() {
  if (!aim || aim.state !== here() || tab.search) return;
  const there = new Set(live.items.map(i => i.path));
  const found = aim.paths.filter(p => there.has(p));
  if (!found.length) return;
  aim.until ??= performance.now() + 10000;
  if (performance.now() > aim.until) return dropAim();
  select(found, found[0], true);
}

function dropAim() {
  aim = null;
}

/** Another program wants to show a folder, or files in it. */
function showFor(wish) {
  if (!tab) {
    asked = wish;
    return;
  }
  const { path, select: files } = wish;
  const unused = tabs.length === 1 && tab.history.length === 1 && here().path === home;
  const open = [tab, ...tabs].find(one => one.history[one.at].path === path);
  if (isLooking()) closeLayer();
  if (open === tab) {
    cancelSearch();
    load(); // The file may be newer than what is shown.
  } else if (open) showTab(open);
  else if (unused) go(path);
  else openTab(path);
  if (files.length) aimAt(files);
}

function toggleHidden() {
  settings.hidden = !settings.hidden;
  save();
  drawContent();
  drawOther();
  drawStatus();
}

function selectAll() {
  here().selection = new Set(live.items.map(i => i.path));
  selectionChanged();
}

let typed = '';
let typedAt = 0;

/** Typing letters jumps to the first name that starts with them. */
function typeAhead(letter) {
  const now = Date.now();
  typed = now - typedAt > 900 ? letter : typed + letter;
  typedAt = now;
  const plain = text => text.toLowerCase().replace(/ي/g, 'ی').replace(/ك/g, 'ک').replace(/[آأإ]/g, 'ا');
  const i = live.items.findIndex(item => plain(item.name).startsWith(plain(typed)));
  if (i >= 0) moveTo(i);
}

const COMMANDS = {
  KeyC: () => toClipboard(false), KeyX: () => toClipboard(true), KeyV: paste, KeyA: selectAll, KeyZ: undo,
  KeyT: () => openTab(here().path), KeyW: () => closeTab(tab), KeyF: () => $('#search').select(), KeyL: editAddress,
  KeyI: () => selected()[0] && look(selected()[0], true), KeyH: toggleHidden, KeyR: () => load(),
  KeyD: () => !noFolder() && !tab.search && here().selection.size && transfer(selected().map(i => i.path), here().path, true),
  Digit1: () => setView('tiles'), Digit2: () => setView('list'), Digit3: () => setView('cols'),
  Tab: () => showTab(tabs[(tabs.indexOf(tab) + 1) % tabs.length]),
};

/** `code` names the physical key, so shortcuts also work with a Persian layout. */
function onKey(event) {
  const inField = /^(INPUT|TEXTAREA)$/.test(event.target.tagName);
  if (event.key === 'Escape' && closeLayer()) return event.preventDefault();
  if (event.target.closest('#panel') && !isOpen()) {
    if (event.key === 'Escape') { event.preventDefault(); hidePanel(); }
    if (command(event) && event.code === 'KeyK') { event.preventDefault(); showPalette(); }
    return;
  }
  if (isOpen() && !isLooking()) return;
  if (inField) {
    if (command(event) && event.code === 'KeyF') event.preventDefault();
    return;
  }
  if (event.target.closest('#places,#bar,#tabs,#jobs') && /^(Enter| )$/.test(event.key)) return;
  // Copies text marked in Quick Look, not the file.
  if (command(event) && event.code === 'KeyC' && isLooking() && String(getSelection())) return;
  const done = run => { event.preventDefault(); run?.(); };
  if (command(event) || (event.ctrlKey && event.code === 'Tab')) {
    if (event.code === 'KeyK') return done(showPalette);
    if (event.shiftKey && event.code === 'KeyN') return done(newFolder);
    if (event.shiftKey && event.code === 'KeyC') return done(copyPath);
    if (event.key === 'ArrowUp') return done(goUp);
    if (COMMANDS[event.code] && !event.altKey) return done(COMMANDS[event.code]);
    return;
  }
  const rtl = document.documentElement.dir === 'rtl';
  if (event.altKey) {
    const back = rtl ? 'ArrowRight' : 'ArrowLeft';
    if (/^Arrow(Left|Right)$/.test(event.key)) return done(() => travel(event.key === back ? -1 : 1));
    if (event.key === 'ArrowUp') return done(goUp);
    if (event.key === 'Enter') return done(COMMANDS.KeyI);
    return;
  }
  const state = here();
  const at = live.items.findIndex(i => i.path === state.cursor);
  const ahead = rtl ? 'ArrowLeft' : 'ArrowRight';
  const page = Math.max(1, Math.floor(live.scroller.clientHeight / live.rowHeight) - 1) * live.perRow;
  switch (event.key) {
    case 'ArrowDown': return done(() => moveTo(at < 0 ? 0 : at + live.perRow, event.shiftKey));
    case 'ArrowUp': return done(() => moveTo(at < 0 ? 0 : at - live.perRow, event.shiftKey));
    case 'ArrowLeft':
    case 'ArrowRight':
      if (tab.view === 'cols' && !tab.search) {
        return done(async () => {
          if (event.key !== ahead) return goUp();
          const [item] = selected();
          if (item?.kind === 'dir') { await go(item.path); moveTo(0); }
        });
      }
      if (live.mode === 'tiles') return done(() => moveTo(at < 0 ? 0 : at + (event.key === ahead ? 1 : -1), event.shiftKey));
      return;
    case 'Home': return done(() => moveTo(0, event.shiftKey));
    case 'End': return done(() => moveTo(live.items.length - 1, event.shiftKey));
    case 'PageDown': return done(() => moveTo(at + page, event.shiftKey));
    case 'PageUp': return done(() => moveTo(at - page, event.shiftKey));
    case 'Enter': return done(() => { closeLayer(); const [item] = selected(); if (item) openItem(item); });
    case ' ': return done(() => { if (isLooking()) closeLayer(); else if (selected()[0] && !isTrash()) look(selected()[0]); });
    case 'Backspace': return done(goUp);
    case 'Delete': return done(() => (event.shiftKey ? deleteNow() : trash()));
    case 'F2': return done(rename);
    case 'F3': return done(toggleTwo);
    case 'F6': return done(() => toOther(!event.shiftKey));
    case 'Tab': return other && !event.target.closest('#side,#bar,#tabs') ? done(changeSide) : undefined;
    case 'F5': return done(() => load());
    case 'Escape': return done(() => (tab.search ? (cancelSearch(), drawBar(), drawContent(), drawStatus()) : select([])));
    default: if (event.key.length === 1) done(() => typeAhead(event.key));
  }
}

/* ---------- window ---------- */

function applyTheme() {
  const dark = settings.theme === 'dark' || (settings.theme === 'auto' && matchMedia('(prefers-color-scheme:dark)').matches);
  document.documentElement.classList.toggle('dark', dark);
  paintGlass();
}

function drawLights() {
  const light = (cls, icon, label, run) => el(`button.${cls}`, { title: label, 'aria-label': label, tabIndex: -1, onclick: run }, glyph(icon));
  $('.lights').replaceChildren(
    light('close', 'close', t('close'), appWindow.close),
    light('min', 'minus', t('minimize'), appWindow.minimize),
    light('max', 'full', t('maximize'), appWindow.toggleMaximize),
  );
}

let pendingLoad;
function backendEvent(event) {
  if (event.type === 'look') lookProgress(event);
  else if (event.type === 'found' && paletteFound(event)) return;
  else if (event.type === 'found' && tab.search?.id === event.id) {
    tab.search.items.push(...event.items);
    drawContent();
    drawStatus();
  } else if (event.type === 'changed') {
    const hit = one => event.paths.some(p => shownIn(one).includes(p));
    if (!tab.search && hit(tab)) reloadSoon();
    if (other && !other.tab.search && hit(other.tab)) loadOther();
  } else if (event.type === 'docker') {
    dockerEvent(event);
  } else if (event.type === 'show') {
    showFor(event);
  } else if (event.type === 'lan') {
    lanEvent();
  } else if (event.type === 'scan') {
    scanEvent(event);
  } else if (event.type === 'job') {
    const ended = jobEvent(event);
    if (!ended) return backupProgress(event);
    if (ended.batch) listEnded(ended.batch);
    if (ended.backup) backupEnded(ended.backup, ended.state);
    if (ended.label === 'plan' || ended.label === 'verify') return;
    if (wantsPassword(ended)) return;
    if (ended.rescued) rescued(ended.rescued);
    else if (ended.problems.length) showProblems(ended.problems);
    else if (ended.state === 'cancelled' && !ended.backup && !ended.batch) toast(t('cancelled'));
    refreshDisks().then(async () => {
      loadOther();
      await load();
      const known = new Set(live.items.map(i => i.path));
      const made = ended.created.filter(p => known.has(p));
      if (made.length && ended.label !== 'undo' && !ended.rescued) select(made);
    });
  }
}

/** Waits while a name is being typed or something is dragged. */
function reloadSoon() {
  clearTimeout(pendingLoad);
  pendingLoad = setTimeout(() => {
    if (busy()) return reloadSoon();
    remember();
    load({ quiet: true });
    if (otherStale) loadOther();
    otherStale = false;
  }, 60);
}

/** Closing in the middle of a copy would leave half a file behind. */
async function closing(event) {
  if (!working()) return;
  event.preventDefault();
  const sure = await ask({
    title: t('closeBusy'), text: t('closeBusyText'),
    buttons: [{ label: t('closeStop'), value: true, style: 'danger' }, { label: t('closeWait'), value: false, style: 'main' }],
  });
  if (!sure) return;
  await stopJobs();
  appWindow.destroy();
}

async function start() {
  i18n.setLanguage(settings.language);
  applyTheme();
  matchMedia('(prefers-color-scheme:dark)').addEventListener('change', applyTheme);
  drawLights();
  startPanel(settings, save);
  startGit(settings, save, {
    redraw: () => { drawStatus(); for (const grid of grids) grid.refresh(); },
    changed: () => load({ quiet: true }),
    show: showInFolder,
  });
  startDocker(settings, save, { redraw: () => tab && here().data && drawStatus(), go: path => go(path), show: showInFolder, home: () => home });
  await onEvent(backendEvent);
  const info = await call('start');
  platform = info.platform;
  startAbout(info.version, settings, save);
  setPlatform(platform);
  document.documentElement.classList.toggle('native', mac());
  document.documentElement.classList.toggle('framed', platform !== 'linux');
  startGlass(settings, save);
  startLan({ redraw: () => tab && live && here().data && drawStatus(), here: () => (noFolder() ? null : here().path) });
  setPlaces(info.places);
  home = info.places.find(p => p.kind === 'home')?.path ?? '/';
  setActions({ go, disks: allDisks, home: () => home, changed: async () => { await refreshDisks(); redrawSidebar(); } });
  setToolActions({ go, undo, changed: () => load({ quiet: true }), show: showInFolder });
  setBackupActions({ go, disks: allDisks, home: () => home });
  await Promise.all([refreshDisks(), loadTags()]);
  addEventListener('keydown', onKey);
  call('default').then(found => { asDefault = found; }).catch(() => {});
  watchHand();
  addEventListener('focus', checkShelf);
  checkShelf();
  await onDragIn(dragIn);
  // Without this the page would open what is dropped on it.
  for (const type of ['dragover', 'drop']) {
    addEventListener(type, e => { if (e.target.tagName !== 'INPUT') e.preventDefault(); });
  }
  addEventListener('contextmenu', e => { if (!/^(INPUT|TEXTAREA|PRE)$/.test(e.target.tagName)) e.preventDefault(); });
  // Side buttons of the mouse.
  addEventListener('mouseup', e => { if (e.button === 3) travel(-1); if (e.button === 4) travel(1); });
  const maximized = async () => $('#window').classList.toggle('max', await appWindow.isMaximized());
  appWindow.onResized(maximized);
  appWindow.onClose(closing);
  watchDisks();
  setInterval(watchDisks, 5000);
  for (const type of ['pointerdown', 'wheel', 'keydown']) addEventListener(type, dropAim, { capture: true, passive: true });
  spot = $('#content');
  openTab(info.first ?? home);
  if (info.select?.length) aimAt(info.select);
  if (asked) showFor(asked);
  if (settings.two) toggleTwo();
  const look = async () => { await refreshHealth(); if (!busy()) redrawSidebar(); };
  look();
  setInterval(look, 30 * 60 * 1000);
}

start().catch(showError);
