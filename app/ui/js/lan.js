import { copyText, el } from './dom.js';
import { call } from './backend.js';
import { date, t } from './i18n.js';
import { glyph } from './icons.js';
import { showError, toast } from './dialogs.js';
import { openPage } from './panel.js';

/* Files shared with other devices in the same network. */
let state = { shares: [], port: null, addresses: [] };
let page = null;
let chosen = null; // One of several addresses of this computer.
let actions = { redraw: () => {}, here: () => null };

export function startLan(given) {
  actions = given;
  refresh();
}

/** Somebody opened, took or sent something. */
export const lanEvent = () => refresh();

const update = next => {
  state = next;
  actions.redraw();
  if (page) draw();
};
const refresh = () => call('lan_state').then(update).catch(() => {});
const ask = (name, input) => call(name, input).then(update).catch(showError);

export async function share(paths) {
  if (!paths.length) return;
  await ask('lan_start', { paths, persian: document.documentElement.lang === 'fa' });
  openLan();
}

export function openLan() {
  const body = el('div.health.lan');
  page = openPage('lan', t('n-title'), body, () => { if (page?.body === body) page = null; });
  draw();
}

export const lanChip = () => state.shares.length > 0
  && el('button.git-chip', { title: t('n-title'), onclick: openLan }, glyph('share'), t('n-chip', { n: state.shares.length }));

const squares = new Map(); // What a camera reads, by address.

/** Black on white in both themes: some cameras read nothing else. */
async function paint(canvas, text) {
  if (!squares.has(text)) squares.set(text, call('lan_code', { text }));
  const { width, dark } = await squares.get(text);
  const [edge, one] = [4, 6];
  canvas.width = canvas.height = (width + 2 * edge) * one;
  const pen = canvas.getContext('2d');
  pen.fillStyle = '#fff';
  pen.fillRect(0, 0, canvas.width, canvas.height);
  pen.fillStyle = '#000';
  dark.forEach((on, i) => on && pen.fillRect((i % width + edge) * one, (Math.floor(i / width) + edge) * one, one, one));
}

function card(one, host) {
  const link = host && `http://${host}:${state.port}/${one.code}`;
  const canvas = el('canvas', { role: 'img', 'aria-label': t('n-scan') });
  if (link) paint(canvas, link).catch(showError);
  const receive = el('input', { type: 'checkbox', checked: one.receive, onchange: () => ask('lan_receive', { id: one.id, receive: receive.checked }) });
  const [first, ...others] = one.names;
  return el('section.shared', { 'data-id': one.id },
    el('div.title', {}, glyph('share'), el('b', {}, el('bdi', {}, first), others.length > 0 && ` ${t('n-more', { n: others.length })}`),
      el('button.btn', { onclick: () => ask('lan_stop', { id: one.id }) }, t('n-stop'))),
    link && el('div.reach', {}, canvas, el('div', {}, el('p', {}, t('n-scan')), el('output', { dir: 'ltr' }, link),
      el('button.btn.main', { onclick: async () => { await copyText(link); toast(t('n-copied')); } }, t('n-copy')))),
    one.folder && el('label.choice', {}, receive, el('div', {}, el('b', {}, t('n-receive')), el('p.dim', {}, t('n-receive-text')))),
    one.log.length > 0 && el('ul.visits', {}, one.log.map(({ who, device, what, kind, time }) => el('li', {},
      el('span', {}, t(`n-${kind}`, { who: `\u2068${device ? `${device}, ${who}` : who}\u2069`, what: `\u2068${what || first}\u2069` })), el('small', {}, date(time))))));
}

function draw() {
  const { addresses, shares, port } = state;
  const host = addresses.includes(chosen) ? chosen : addresses[0];
  const folder = actions.here();
  const parts = [];
  if (shares.length && !host) parts.push(el('div.problem', {}, el('b', {}, t('n-alone'))));
  if (addresses.length > 1) {
    parts.push(el('label.entry', {}, el('span', {}, t('n-network')),
      el('select', { dir: 'ltr', onchange: e => { chosen = e.target.value; draw(); } }, addresses.map(a => el('option', { value: a, selected: a === host }, a)))));
  }
  parts.push(...shares.map(one => card(one, host)));
  if (!shares.length) {
    parts.push(el('div.all-done.idle', {}, el('i', {}, glyph('share')), el('b', {}, t('n-none')), el('p', {}, t('n-none-text')),
      folder && el('button.btn.main', { onclick: () => share([folder]) }, t('n-here'))));
  } else {
    parts.push(el('p.dim', {}, t('n-safe')), el('p.dim', {}, t('n-wall', { port: `\u2066${port}\u2069` })));
  }
  page.body.replaceChildren(...parts);
}
