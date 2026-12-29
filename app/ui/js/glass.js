import { el } from './dom.js';
import { backdrop, call, nativeGlass } from './backend.js';
import { num, t } from './i18n.js';
import { openPage } from './panel.js';

/* The see-through look. Windows and macOS blur what is behind the window themselves.
 * Linux desktops do not, so there it is the blurred wallpaper, or plain transparency. */
const START = { on: false, much: 55, look: 'frost' };
let settings = { glass: START };
let save = () => {};
let wallpaper; // Its version, null when there is none, undefined before the first look.
let lookedAt = -1e9;

const root = document.documentElement;
const native = () => root.classList.contains('framed');

/** How solid each part stays, in percent. The files stay the easiest to read. */
export function solid({ much, look }, own) {
  const [side, bar, files] = own || look === 'frost' ? [0.78, 0.62, 0.52] : [0.55, 0.45, 0.38];
  return { side: 100 - much * side, bar: 100 - much * bar, files: 100 - much * files };
}

export function paintGlass() {
  const { on, look } = settings.glass;
  const dark = root.classList.contains('dark');
  const frost = on && !native() && look === 'frost';
  root.classList.toggle('glass', on);
  root.classList.toggle('frost', frost);
  for (const [part, value] of Object.entries(solid(settings.glass, native()))) root.style.setProperty(`--${part}-solid`, `${value.toFixed(1)}%`);
  if (native()) nativeGlass(on, settings.theme === 'auto' ? null : settings.theme);
  if (!frost) return;
  if (wallpaper === undefined) return void lookAtWallpaper();
  if (wallpaper) root.style.setProperty('--backdrop', `url("${backdrop(dark, wallpaper)}")`);
  else root.style.removeProperty('--backdrop');
}

/** The wallpaper may have changed while one was somewhere else. */
export async function lookAtWallpaper() {
  const { on, look } = settings.glass;
  if (!on || native() || look !== 'frost' || performance.now() - lookedAt < 20000) return;
  lookedAt = performance.now();
  const found = await call('backdrop').catch(() => null);
  if (found === wallpaper) return;
  wallpaper = found;
  paintGlass();
}

function change(part) {
  Object.assign(settings.glass, part);
  if (part.on || part.look) lookedAt = -1e9;
  save();
  paintGlass();
  lookAtWallpaper();
}

export function openGlass() {
  const { glass } = settings;
  const on = el('input', { type: 'checkbox', checked: glass.on, onchange: () => { change({ on: on.checked }); follow(); } });
  const value = el('output');
  const much = el('input', { type: 'range', min: 10, max: 100, step: 1, value: glass.much, 'aria-label': t('gl-much'), oninput: () => { change({ much: Number(much.value) }); follow(); } });
  const looks = ['frost', 'clear'].map(look => el('label.choice', {},
    el('input', { type: 'radio', name: 'look', checked: glass.look === look, onchange: () => change({ look }) }),
    el('div', {}, el('b', {}, t(`gl-${look}`)), el('p.dim', {}, t(`gl-${look}-text`)))));
  const more = el('div.glass-more', {}, el('label.much', {}, el('span', {}, t('gl-much')), much, value), !native() && looks);
  const follow = () => {
    more.classList.toggle('off', !glass.on);
    for (const input of more.querySelectorAll('input')) input.disabled = !glass.on;
    value.textContent = `${num(glass.much)}٪`.replace('٪', root.lang === 'fa' ? '٪' : '%');
  };
  follow();
  openPage('glass', t('glass'), el('div.health.glass-page', {}, el('label.choice.first', {}, on, el('div', {}, el('b', {}, t('gl-on')), el('p.dim', {}, t('gl-on-text')))), more));
}

export function startGlass(kept, keep) {
  [settings, save] = [kept, keep];
  settings.glass = { ...START, ...settings.glass };
  paintGlass();
  addEventListener('focus', lookAtWallpaper);
}
