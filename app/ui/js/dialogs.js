import { $, el } from './dom.js';
import { t, size, date, errorText } from './i18n.js';
import { call, picture } from './backend.js';
import { baseName } from './paths.js';
import { fileIcon, glyph, hasThumb, kindOf } from './icons.js';

const layer = () => $('#layer');
let onClose = null;

export const isOpen = () => layer().childElementCount > 0;

export function closeLayer() {
  if (!isOpen()) return false;
  layer().replaceChildren();
  const done = onClose;
  onClose = null;
  done?.();
  return true;
}

function show(node, closed) {
  closeLayer();
  onClose = closed;
  layer().append(node);
}

/** Keeps Tab inside the dialog. */
function trap(event) {
  if (event.key !== 'Tab') return;
  const all = [...event.currentTarget.querySelectorAll('button,input')];
  const next = all.indexOf(document.activeElement) + (event.shiftKey ? -1 : 1);
  event.preventDefault();
  all.at(next % all.length)?.focus();
}

/** Resolves to the chosen value, or null when dismissed. */
export function ask({ title, text, list = [], code = false, buttons }) {
  return new Promise(resolve => {
    let answer = null;
    const choose = value => () => {
      answer = value;
      closeLayer();
    };
    const box = el('div.box.dialog', { role: 'alertdialog', 'aria-label': title, onkeydown: trap },
      el('h3', {}, title),
      text && el('p', {}, text),
      list.length > 0 && el(code ? 'ul.code' : 'ul', { dir: code ? 'ltr' : null }, list.slice(0, 50).map(line => el('li', {}, line))),
      el('div.acts', {}, buttons.map(b => el(`button.btn${b.style ? '.' + b.style : ''}`, { onclick: choose(b.value) }, b.label))));
    const shade = el('div.shade', { onpointerdown: e => e.target === shade && closeLayer() }, box);
    show(shade, () => resolve(answer));
    (box.querySelector('.main') ?? box.querySelector('button')).focus();
  });
}

/** A large page on top of the window. */
export function openBox(title, body, closed) {
  const shade = el('div.shade', { onpointerdown: e => e.target === shade && closeLayer() },
    el('div.box.page', { role: 'dialog', 'aria-label': title },
      el('header', {}, el('b', {}, title), el('button.tool', { title: t('close'), 'aria-label': t('close'), onclick: closeLayer }, glyph('close'))), body));
  show(shade, closed);
  shade.querySelector('.tool').focus({ focusVisible: false });
}

/** Something without a title, near the top of the window. */
export function openPlain(box, closed) {
  const shade = el('div.shade.clear.high', { onpointerdown: e => e.target === shade && closeLayer() }, box);
  show(shade, closed);
}

let hide;
export const clearToast = () => $('#toast').replaceChildren();
export function toast(text, action) {
  clearTimeout(hide);
  const note = el('div.note', {}, el('span', {}, text));
  if (action) note.append(el('button', { onclick: () => { clearToast(); action.run(); } }, action.label));
  $('#toast').replaceChildren(note);
  hide = setTimeout(clearToast, action?.stay ?? (action ? 8000 : 4500));
}

export function showError(failure) {
  const name = baseName(failure.path ?? '');
  console.error(failure);
  toast(name ? `${errorText(failure)}: ${name}` : errorText(failure));
}

export function showProblems(problems) {
  const lines = problems.map(p => `${baseName(p.path)}: ${errorText(p)}`);
  return ask({ title: t('problems', { n: problems.length }), list: lines, buttons: [{ label: t('ok'), value: true, style: 'main' }] });
}

/** The colours of a file, to turn on and off. */
const colorRow = ({ colors, on, run }) => el('div.colors', {}, colors.map(color => el(`button.tag.${color}${on.includes(color) ? '.on' : ''}`, {
  role: 'menuitemcheckbox', 'aria-checked': on.includes(color), title: t(`tag-${color}`), 'aria-label': t(`tag-${color}`),
  onclick: () => { closeLayer(); run(color, !on.includes(color)); },
})));

/** `entries`: { label, run, icon?, keys?, on?, off? }, { colors } or null for a line. */
export function menu(x, y, entries) {
  const list = el('div.menu', { role: 'menu' }, entries.map(entry => entry?.colors ? colorRow(entry) : entry
    ? el('button', { role: 'menuitem', 'aria-current': entry.on ? 'true' : null, disabled: !!entry.off, onclick: () => { closeLayer(); entry.run(); } },
      el('i', {}, entry.icon && glyph(entry.icon)), el('span', {}, entry.label), entry.on ? glyph('check', 'on') : entry.keys && el('kbd', {}, entry.keys))
    : el('hr')));
  // The pointer and the keyboard mark the same entry, never two.
  list.addEventListener('pointermove', event => {
    const entry = event.target.closest('[role=menuitem]:not(:disabled)');
    if (entry && entry !== document.activeElement) entry.focus({ focusVisible: false });
  });
  list.addEventListener('keydown', event => {
    const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
    if (!step) return;
    event.preventDefault();
    const all = [...list.querySelectorAll('button:not(:disabled)')];
    all.at((all.indexOf(document.activeElement) + step) % all.length).focus();
  });
  const shade = el('div.shade.clear', {
    onpointerdown: e => e.target === shade && closeLayer(),
    oncontextmenu: e => e.preventDefault(),
  }, list);
  show(shade);
  const place = document.documentElement.dir === 'rtl' ? x - list.offsetWidth : x;
  list.style.left = `${Math.max(6, Math.min(place, innerWidth - list.offsetWidth - 6))}px`;
  list.style.top = `${Math.max(6, Math.min(y, innerHeight - list.offsetHeight - 6))}px`;
  list.querySelector('button:not(:disabled)')?.focus({ focusVisible: false });
}

let looking = 0;

/** Quick Look. The arrow keys keep working in the list behind it. */
export async function look(item, details = false) {
  const mine = ++looking;
  const body = el('div.body');
  const box = el('div.box.look', { role: 'dialog', 'aria-label': item.name },
    el('header', {}, el('b', {}, item.name), el('button.tool', { title: t('close'), onclick: closeLayer }, glyph('close'))), body);
  const shade = el('div.shade.clear', { onpointerdown: e => e.target === shade && closeLayer() }, box);
  show(shade, () => { looking++; });
  layer().dataset.look = 'yes';

  const about = async () => {
    const facts = el('dl.facts');
    const fact = (label, value) => {
      const dd = el('dd', { dir: 'auto' }, value);
      facts.append(el('dt', {}, label), dd);
      return dd;
    };
    body.replaceChildren(el('div.about', {}, el('div.pic', {}, fileIcon(item)), facts));
    fact(t('kind'), t(kindOf(item)));
    const sum = fact(t('size'), item.kind === 'dir' ? t('measuring') : size(item.size));
    fact(t('time'), date(item.time));
    try {
      const info = await call('info', { path: item.path });
      if (mine !== looking) return;
      if (info.created) fact(t('created'), date(info.created));
      if (info.folder) fact(t('where'), info.folder);
      if (item.link != null) fact(t('link'), item.link);
      if (info.mode) fact(t('mode'), info.mode);
      if (!info.portable) facts.append(el('dt', {}, ''), el('dd', {}, t('notPortable')));
      if (item.kind === 'dir') {
        const total = await call('measure', { paths: [item.path] });
        if (total.complete) sum.textContent = t('files', { size: size(total.bytes), n: total.files });
      }
    } catch (error) {
      if (mine === looking) facts.append(el('dt', {}, ''), el('dd', {}, errorText(error)));
    }
  };

  if (details || item.kind !== 'file') return about();
  if (hasThumb(item)) {
    const image = el('img', { alt: item.name, src: picture(item, 1600) });
    image.addEventListener('error', about, { once: true });
    body.append(image);
    return;
  }
  try {
    const { text, truncated } = await call('text', { path: item.path });
    if (mine !== looking) return;
    if (text == null) return about();
    body.append(el('pre', { tabIndex: 0 }, text));
    if (truncated) body.append(el('p', {}, t('truncated')));
  } catch {
    if (mine === looking) about();
  }
}

export const isLooking = () => isOpen() && !!$('#layer .look');
