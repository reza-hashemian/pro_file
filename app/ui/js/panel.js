import { $, el } from './dom.js';
import { glyph } from './icons.js';
import { t } from './i18n.js';
import { toast } from './dialogs.js';

/* Pages beside the files. They stay while one works in the folders, and hiding
 * the panel keeps them too: only their close button ends them. */
const ICONS = { health: 'pulse', backup: 'backup', space: 'space', leftovers: 'broom', twins: 'twins', git: 'branch', docker: 'docker', about: 'info', glass: 'glass', lan: 'share' };
const pages = []; // { kind, title, body, closed, top }
let front = null;
let hidden = false;
let settings = { panel: 400 };
let save = () => {};

const panel = () => $('#panel');
export const inFront = page => !hidden && front === page;

/** Opens a page. One of the same kind is replaced. */
export function openPage(kind, title, body, closed = () => {}) {
  const page = { kind, title, body, closed, top: 0 };
  const at = pages.findIndex(p => p.kind === kind);
  if (at < 0) pages.push(page);
  else pages.splice(at, 1, page)[0].closed();
  reveal(page);
  return page;
}

export function reveal(page = front) {
  if (front && front !== page) front.top = front.body.scrollTop;
  [front, hidden] = [page, false];
  draw();
  panel().focus({ focusVisible: false });
}

export function closePage(page) {
  const at = pages.indexOf(page);
  if (at < 0) return;
  pages.splice(at, 1);
  page.closed();
  if (front !== page) return draw();
  front = pages[at] ?? pages.at(-1) ?? null;
  draw();
  if (!front) leave();
}

export function hidePanel() {
  if (!front || hidden) return;
  front.top = front.body.scrollTop;
  hidden = true;
  draw();
  leave();
}

/** The files get the keyboard back. */
const leave = () => $('#content .scroll')?.focus({ focusVisible: false });

/** Says that a long look has ended, unless the person is watching it. */
export function ready(page) {
  if (pages.includes(page) && !inFront(page)) toast(t('p-ready', { title: page.title }), { label: t('h-show'), run: () => reveal(page) });
}

const tool = (icon, label, run) => el('button.tool', { title: t(label), 'aria-label': t(label), onclick: run }, glyph(icon));

function draw() {
  const box = panel();
  box.hidden = !front || hidden;
  const button = $('#panel-button');
  if (button) {
    button.hidden = !front;
    button.classList.toggle('on', !box.hidden);
    button.setAttribute('aria-pressed', String(!box.hidden));
  }
  if (!front) return box.replaceChildren();
  box.setAttribute('aria-label', front.title);
  const names = pages.length > 1
    ? el('div.names', { role: 'tablist' }, pages.map(page => el('button', { role: 'tab', 'aria-selected': String(page === front), title: page.title, 'aria-label': page.title, onclick: () => reveal(page) },
      glyph(ICONS[page.kind]), page === front && el('span', {}, page.title))))
    : el('b', {}, front.title);
  const { body, top } = front;
  box.replaceChildren(el('header', {}, names, tool('minus', 'p-hide', hidePanel), tool('close', 'close', () => closePage(front))), body, grip());
  body.scrollTop = top;
}

/** Pulls the panel wider or narrower. */
function grip() {
  const start = event => {
    event.preventDefault();
    const rtl = document.documentElement.dir === 'rtl';
    const move = e => resize(rtl ? e.clientX : innerWidth - e.clientX);
    const stop = () => {
      removeEventListener('pointermove', move);
      removeEventListener('pointerup', stop);
      removeEventListener('pointercancel', stop);
      save();
    };
    addEventListener('pointermove', move);
    addEventListener('pointerup', stop);
    addEventListener('pointercancel', stop);
  };
  return el('div.grip', { onpointerdown: start });
}

function resize(width) {
  settings.panel = Math.round(Math.max(320, Math.min(width, innerWidth - 500, 760)));
  panel().style.setProperty('--panel', `${settings.panel}px`);
}

/** The button in the toolbar. It is there while something is open. */
export const panelButton = () => el('button.tool', { id: 'panel-button', hidden: !front, title: t('p-toggle'), 'aria-label': t('p-toggle'),
  'aria-pressed': String(!!front && !hidden), onclick: () => (hidden ? reveal() : hidePanel()) }, glyph('panel'));

export function startPanel(kept, keep) {
  [settings, save] = [kept, keep];
  settings.panel ??= 400;
  panel().style.setProperty('--panel', `${settings.panel}px`);
}
