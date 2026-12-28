import { el } from './dom.js';
import { call } from './backend.js';
import { t } from './i18n.js';
import { showError, toast } from './dialogs.js';
import { openPage } from './panel.js';

const SITE = 'github.com/reza-hashemian/pro_file';
const NEWEST = 'https://api.github.com/repos/reza-hashemian/pro_file/releases/latest';
const DAY = 24 * 3600 * 1000;
let version = '0.0.0';
let settings = {};
let save = () => {};

/** Whether version `a` comes after `b`: 0.10.0 is after 0.9.1. */
export function isNewer(a, b) {
  const [x, y] = [a, b].map(v => v.replace(/^v/, '').split(/[.+-]/).slice(0, 3).map(n => Number.parseInt(n, 10) || 0));
  for (let i = 0; i < 3; i++) if ((x[i] ?? 0) !== (y[i] ?? 0)) return (x[i] ?? 0) > (y[i] ?? 0);
  return false;
}

/** Only asks GitHub for the newest version. Nothing about the person is sent. */
async function newest() {
  const answer = await fetch(NEWEST, { headers: { Accept: 'application/vnd.github+json' }, credentials: 'omit', referrerPolicy: 'no-referrer', signal: AbortSignal.timeout(15000) });
  if (!answer.ok) throw new Error(`GitHub: ${answer.status}`);
  const { tag_name: name, body } = await answer.json();
  if (typeof name !== 'string') throw new Error('GitHub: no version');
  return { name: name.replace(/^v/, ''), notes: String(body ?? '').slice(0, 3000) };
}

const visit = page => call('site', { page }).catch(showError);
const words = v => `\u2066${v}\u2069`;

export function openAbout() {
  const result = el('div', { role: 'status' });
  const check = async () => {
    button.disabled = true;
    result.replaceChildren(el('p.dim', {}, el('i.spin'), t('u-checking')));
    try {
      const found = await newest();
      result.replaceChildren(...(isNewer(found.name, version)
        ? [el('div.fresh', {}, el('b', {}, t('u-new', { v: words(found.name) })), found.notes && el('pre', { dir: 'auto' }, found.notes),
          el('div.acts', {}, el('button.btn.main', { onclick: () => visit('releases') }, t('u-get'))))]
        : [el('p.good', {}, t('u-latest'))]));
    } catch (error) {
      console.warn(error);
      result.replaceChildren(el('div.problem', {}, el('b', {}, t('u-failed'))));
    }
    button.disabled = false;
  };
  const button = el('button.btn.main', { onclick: check }, t('u-check'));
  const daily = el('input', { type: 'checkbox', checked: !!settings.updates, onchange: () => { settings.updates = daily.checked; save(); } });
  openPage('about', t('about'), el('div.health.about', {},
    el('img', { src: 'icon.png', alt: '', width: 72, height: 72 }), el('h3', {}, 'Pro File'), el('p.dim', {}, t('u-version', { v: words(version) })),
    el('div.acts', {}, button), result, el('label.daily', {}, daily, el('span', {}, t('u-daily'))),
    el('h4', {}, t('u-site')), el('button.link', { dir: 'ltr', onclick: () => visit('home') }, SITE), el('button.link', { onclick: () => visit('issues') }, t('u-issues'))));
}

export async function startAbout(current, kept, keep) {
  [version, settings, save] = [current, kept, keep];
  if (!settings.updates || Date.now() - (settings.updatesAt ?? 0) < DAY) return;
  settings.updatesAt = Date.now();
  save();
  const found = await newest().catch(() => null);
  if (found && isNewer(found.name, version)) toast(t('u-new', { v: words(found.name) }), { label: t('h-show'), run: openAbout });
}
