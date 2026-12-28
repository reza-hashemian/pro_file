import { el } from './dom.js';
import { call } from './backend.js';
import { kindOf } from './icons.js';
import { t, size, date, errorText } from './i18n.js';
import { ask, closeLayer, openBox, showError, toast } from './dialogs.js';

/* Long looks at a folder: what fills it, what can go, what is there twice. */
let page = null; // { body, id, path, kind }
let actions = { go() {}, changed() {} };
let newest = 0;

export const setToolActions = next => { actions = next; };

const button = (label, onclick, style = '', off = false) => el(`button.btn${style}`, { onclick, disabled: off }, label);
const path = text => el('bdi', { dir: 'ltr' }, text);
const lastPart = text => text.split('/').filter(Boolean).pop() ?? text;

function open(kind) {
  const body = el('div.health.tools');
  const mine = page = { body, kind };
  openBox(t(kind), body, () => {
    if (page !== mine) return;
    page = null;
    call('look_stop', { path: '/', id: ++newest }).catch(() => {});
  });
}

const fill = (...parts) => page.body.replaceChildren(...parts.flat().filter(Boolean));

/** Runs the look and gives its result, or nothing when the person moved on. */
async function look(kind, where) {
  if (page?.kind !== kind) open(kind);
  const mine = page;
  mine.path = where;
  mine.id = ++newest;
  const { id } = mine;
  mine.wait = el('p');
  fill(el('div.wait', {}, el('b', {}, t('t-looking')), path(where), mine.wait), el('div.acts', {}, button(t('cancel'), closeLayer)));
  try {
    const result = await call(`look_${kind}`, { path: where, id });
    return page === mine && mine.id === id && result.complete ? result : null;
  } catch (error) {
    if (page === mine && mine.id === id) fill(el('p.wait', {}, errorText(error)));
    return null;
  }
}

export function lookProgress({ id, files, bytes }) {
  if (page?.id === id) page.wait.textContent = t('t-seen', { n: files, size: size(bytes) });
}

/* ---------- what fills a folder ---------- */

/** Squarified treemap: areas follow the sizes, and boxes stay close to squares. */
export function layout(sizes, width, height) {
  const boxes = [];
  const total = sizes.reduce((a, b) => a + b, 0);
  if (!total) return boxes;
  const areas = sizes.map(s => (s / total) * width * height);
  let [x, y, w, h, i] = [0, 0, width, height, 0];
  while (i < areas.length) {
    const side = Math.min(w, h);
    let [sum, count, worst] = [0, 0, Infinity];
    while (i + count < areas.length) {
      const next = sum + areas[i + count];
      const [big, small] = [areas[i], areas[i + count]];
      const ratio = Math.max((side * side * big) / (next * next), (next * next) / (side * side * small));
      if (count && ratio > worst) break;
      [sum, worst] = [next, ratio];
      count++;
    }
    const thick = sum / side;
    let along = 0;
    for (const area of areas.slice(i, i + count)) {
      const long = area / thick;
      boxes.push(w >= h ? [x, y + along, thick, long] : [x + along, y, long, thick]);
      along += long;
    }
    if (w >= h) { x += thick; w -= thick; } else { y += thick; h -= thick; }
    i += count;
  }
  return boxes;
}

export async function openSpace(where) {
  const result = await look('space', where);
  if (!result) return;
  const all = result.items.filter(i => i.bytes > 0);
  // Boxes of a few pixels tell nothing.
  const shown = all.filter(i => i.bytes >= result.bytes / 400).slice(0, 60);
  const rest = all.slice(shown.length);
  const sizes = shown.map(i => i.bytes);
  const restBytes = rest.reduce((sum, i) => sum + i.bytes, 0);
  // Too thin to see or to click: said in words below instead.
  const restShown = restBytes > result.bytes / 50;
  if (restShown) sizes.push(restBytes);
  const [width, height] = [600, 360];
  const map = el('div.map');
  layout(sizes, width, height).forEach(([x, y, w, h], i) => {
    const one = shown[i];
    const name = one ? one.item.name : t('t-rest', { n: rest.length });
    const folder = one?.item.kind === 'dir' && one.item.link == null;
    const box = el('button.' + (one ? kindOf(one.item) : 'rest'), {
      title: `${name}\n${size(sizes[i])}`, disabled: !one,
      onclick: () => { if (folder) openSpace(one.item.path); else { closeLayer(); actions.show(one.item.path); } },
    }, w > 54 && h > 34 && el('b', { dir: 'auto' }, name), w > 54 && h > 50 && el('span', { dir: 'auto' }, size(sizes[i])));
    // Padding would make a thin box wider than its share.
    if (w < 20 || h < 12) box.style.padding = 0;
    Object.assign(box.style, { left: `${(x / width) * 100}%`, top: `${(y / height) * 100}%`, width: `${(w / width) * 100}%`, height: `${(h / height) * 100}%` });
    map.append(box);
  });
  const up = where.split('/').slice(0, -1).join('/') || '/';
  fill(
    el('div.sum', {}, el('div', {}, el('b', {}, size(result.bytes)), el('p', {}, path(where))),
      where !== '/' && button(t('up'), () => openSpace(up))),
    all.length ? map : el('p.wait', {}, t('emptyFolder')),
    rest.length > 0 && !restShown && el('p.aside', {}, `${t('t-rest', { n: rest.length })}: ${size(restBytes)}`),
    result.closed > 0 && el('p.aside', {}, t('t-closed', { n: result.closed })),
    el('div.acts', {}, button(t('t-open'), () => { closeLayer(); actions.go(where); })),
  );
}

/* ---------- what can go ---------- */

const MONTH = 30 * 24 * 3600 * 1000;

/** A list with boxes to tick. `lines`: { key, node, on } */
export function choices(lines, changed) {
  const picked = new Set(lines.filter(l => l.on).map(l => l.key));
  const nodes = lines.map(({ key, node }) => {
    const box = el('input', { type: 'checkbox', checked: picked.has(key), onchange: () => {
      if (box.checked) picked.add(key);
      else picked.delete(key);
      changed();
    } });
    return el('label.choice', {}, box, node);
  });
  return { picked, nodes };
}

export async function openLeftovers(where) {
  const result = await look('leftovers', where);
  if (!result) return;
  // Dust like single __pycache__ folders only hides what matters.
  const items = result.items.filter(i => i.bytes >= 1e6);
  const old = i => Date.now() - i.used > MONTH;
  const total = items.reduce((sum, i) => sum + i.bytes, 0);
  const clean = button('', () => removeLeftovers(where, items.filter(i => picked.has(i.path))), '.danger');
  const update = () => {
    clean.textContent = t('t-clean', { size: size(items.filter(i => picked.has(i.path)).reduce((sum, i) => sum + i.bytes, 0)) });
    clean.disabled = !picked.size;
  };
  const { picked, nodes } = choices(items.map(i => ({ key: i.path, on: old(i), node: el('div', {},
    el('div.title', {}, el('b', { dir: 'auto' }, lastPart(i.project)), el('small', {}, lastPart(i.path)), el('span', {}, size(i.bytes))),
    el('p', {}, i.used ? t('t-used', { when: date(i.used) }) : t(`k-${i.kind}`)),
    i.unlisted && el('p.warn', {}, t('t-unlisted'))) })), update);
  update();
  fill(
    el('div.sum', {}, el('div', {}, el('b', {}, items.length ? t('t-can-go', { size: size(total) }) : t('t-nothing')), el('p', {}, path(where)))),
    items.length > 0 && el('p.aside', {}, t('t-leftovers')),
    nodes,
    items.length > 0 && el('div.acts', {}, clean),
  );
}

async function removeLeftovers(where, items) {
  const sure = await ask({
    title: t('t-clean-title', { n: items.length }), text: t(items.some(i => i.unlisted) ? 't-clean-list' : 't-clean-text'),
    list: items.map(i => i.path), code: true,
    buttons: [{ label: t('cancel'), value: false, style: 'main' }, { label: t('deleteDo'), value: true, style: 'danger' }],
  });
  if (sure) {
    toast(t('t-cleaning'));
    try {
      const { saved } = await call('look_remove', { paths: items.map(i => i.path) });
      toast(saved.length ? t('t-cleaned-list', { n: saved.length }) : t('t-cleaned'));
    } catch (error) {
      showError(error);
    }
    actions.changed();
  }
  openLeftovers(where);
}

/* ---------- what is there twice ---------- */

export async function openTwins(where) {
  const result = await look('twins', where);
  if (!result) return;
  const wasted = result.groups.reduce((sum, g) => sum + g.bytes * (g.items.length - 1), 0);
  const picked = new Map(); // path → bytes
  const remove = button('', async () => {
    const paths = [...picked.keys()];
    try {
      await call('trash', { paths });
      toast(t('trashed', { n: paths.length }), { label: t('undo'), run: actions.undo });
    } catch (error) {
      return showError(error);
    }
    actions.changed();
    openTwins(where);
  }, '.main');
  const update = () => {
    remove.textContent = t('t-trash', { n: picked.size, size: size([...picked.values()].reduce((a, b) => a + b, 0)) });
    remove.disabled = !picked.size;
  };
  update();
  const groups = result.groups.slice(0, 100).map(({ bytes, items }) => {
    const boxes = items.map(item => el('input', { type: 'checkbox', onchange: event => {
      if (event.target.checked) picked.set(item.path, bytes);
      else picked.delete(item.path);
      // One of them always stays.
      const left = boxes.filter(b => !b.checked);
      for (const box of boxes) box.disabled = left.length === 1 && left[0] === box;
      update();
    } }));
    return el('div.twins', {}, el('div.title', {}, el('b', { dir: 'auto' }, items[0].name), el('span', {}, t('t-each', { n: items.length, size: size(bytes) }))),
      items.map((item, i) => el('label.choice', {}, boxes[i], el('div', {}, path(item.path)))));
  });
  fill(
    el('div.sum', {}, el('div', {}, el('b', {}, groups.length ? t('t-twice', { size: size(wasted) }) : t('t-no-twins')), el('p', {}, path(where)))),
    groups.length > 0 && el('p.aside', {}, t('t-twins')),
    groups,
    result.count > groups.length && el('p.aside', {}, t('b-more', { n: result.count - groups.length })),
    groups.length > 0 && el('div.acts', {}, remove),
  );
}

