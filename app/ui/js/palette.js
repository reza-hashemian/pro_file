import { el } from './dom.js';
import { call } from './backend.js';
import { glyph } from './icons.js';
import { t } from './i18n.js';
import { closeLayer, openPlain } from './dialogs.js';

/* Any command or folder, found by typing. */
let state = null; // { fixed, found, list, input, at, id }
// Far from the numbers the search field uses.
let newest = 1e9;

/** The same folding as the search in Rust, for the few entries known here. */
const fold = text => text.toLowerCase().replace(/[يىئ]/g, 'ی').replace(/ك/g, 'ک').replace(/[أإآ]/g, 'ا').replace(/\u200c/g, '').trim();

/** `entries`: { label, hint?, icon?, run }. `root`: where folders are looked for. */
export function openPalette(entries, root, go) {
  const input = el('input', { type: 'text', dir: 'auto', placeholder: t('p-hint'), 'aria-label': t('palette') });
  const list = el('div.finds', { role: 'listbox' });
  const mine = state = { fixed: entries.map(e => ({ ...e, key: fold(`${e.label} ${e.hint ?? ''}`) })), found: [], shown: [], list, input, at: 0, id: 0 };
  let wait;
  openPlain(el('div.box.palette', { role: 'dialog', 'aria-label': t('palette') }, input, list), () => {
    clearTimeout(wait);
    state = null;
    call('search', { path: root, text: '', id: ++newest }).catch(() => {});
  });
  input.addEventListener('input', () => {
    mine.found = [];
    mine.at = 0;
    mine.id = ++newest;
    const text = input.value.trim();
    clearTimeout(wait);
    wait = setTimeout(() => call('search', { path: root, text: text.length > 1 ? text : '', id: mine.id }).catch(() => {}), 160);
    draw();
  });
  input.addEventListener('keydown', event => {
    const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
    if (step && mine.shown.length) {
      event.preventDefault();
      mine.at = (mine.at + step + mine.shown.length) % mine.shown.length;
      mark();
    }
    if (event.key === 'Enter') { event.preventDefault(); choose(mine.shown[mine.at]); }
    if (event.key === 'Tab') event.preventDefault();
  });
  mine.go = go;
  draw();
  input.focus();
}

function choose(entry) {
  if (!entry) return;
  closeLayer();
  entry.run();
}

export function paletteFound({ id, items }) {
  if (state?.id !== id) return false;
  const { go } = state;
  for (const item of items) {
    if (item.kind !== 'dir' || state.found.length >= 40) continue;
    state.found.push({ label: item.name, hint: item.path, icon: 'plus', run: () => go(item.path) });
  }
  draw();
  return true;
}

function draw() {
  const words = fold(state.input.value).split(/\s+/).filter(Boolean);
  const hits = state.fixed.filter(e => words.every(w => e.key.includes(w)));
  // What starts with the text is what was meant.
  hits.sort((a, b) => b.key.startsWith(words[0] ?? '') - a.key.startsWith(words[0] ?? ''));
  const known = new Set(hits.map(e => e.hint));
  state.shown = [...hits, ...state.found.filter(e => !known.has(e.hint))].slice(0, 60);
  state.at = Math.min(state.at, Math.max(0, state.shown.length - 1));
  state.list.replaceChildren(...state.shown.map(entry => el('button', { role: 'option', tabIndex: -1, onclick: () => choose(entry) },
    glyph(entry.icon ?? 'gear'), el('span', { dir: 'auto' }, entry.label), entry.hint && el('small', { dir: 'ltr' }, entry.hint))));
  if (!state.shown.length) state.list.append(el('p', {}, t('nothingFound')));
  mark();
}

function mark() {
  [...state.list.querySelectorAll('button')].forEach((node, i) => {
    node.classList.toggle('on', i === state.at);
    node.setAttribute('aria-selected', i === state.at);
    if (i === state.at) node.scrollIntoView({ block: 'nearest' });
  });
}

