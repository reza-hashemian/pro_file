import { el } from './dom.js';
import { call } from './backend.js';
import { kindOf } from './icons.js';
import { t, size, date, errorText } from './i18n.js';
import { ask, showError, toast } from './dialogs.js';
import { closePage, openPage, ready, reveal } from './panel.js';
import { baseName, isRoot, parentOf } from './paths.js';

/* Long looks at a folder: what fills it, what can go, what is there twice. */
const pages = new Map(); // kind → { body, id, path, seen }
let actions = { go() {}, changed() {} };
let newest = 0;

export const setToolActions = next => { actions = next; };

const button = (label, onclick, style = '', off = false) => el(`button.btn${style}`, { onclick, disabled: off }, label);
const path = text => el('bdi', { dir: 'ltr' }, text);
const lastPart = text => baseName(text) || text;

function open(kind) {
  const page = { kind, body: el('div.health.tools'), seen: new Map() };
  page.shown = openPage(kind, t(kind), page.body, () => {
    if (pages.get(kind) === page) pages.delete(kind);
    stop(page);
  });
  pages.set(kind, page);
  return page;
}

const stop = ({ path: where, id }) => where && call('look_stop', { path: where, id }).catch(() => {});
const fill = (page, ...parts) => page.body.replaceChildren(...parts.flat().filter(Boolean));
/** Goes to the file in the list. The page stays. */
const showFile = where => el('button.link', { title: t('t-show'), onclick: () => actions.show(where) }, path(where));
const again = run => button(t('p-again'), run);

/** Runs the look and gives its page and result, or nothing when the person moved on.
 * Folders seen before come back at once, unless `fresh`. */
async function look(kind, where, fresh = true) {
  const page = pages.get(kind) ?? open(kind);
  stop(page);
  const id = ++newest;
  Object.assign(page, { path: where, id, wait: el('p') });
  if (fresh) page.seen.clear();
  if (page.seen.has(where)) return { page, result: page.seen.get(where) };
  fill(page, el('div.wait', {}, el('i.spin'), el('b', {}, t('t-looking')), path(where), page.wait), el('div.acts', {}, button(t('cancel'), () => closePage(page.shown))));
  try {
    const result = await call(`look_${kind}`, { path: where, id });
    if (page.id !== id || !result.complete) return {};
    page.seen.set(where, result);
    ready(page.shown);
    return { page, result };
  } catch (error) {
    if (page.id === id) fill(page, el('p.wait', {}, errorText(error)));
    return {};
  }
}

export function lookProgress({ id, files, bytes }) {
  const page = [...pages.values()].find(p => p.id === id);
  if (page) page.wait.textContent = t('t-seen', { n: files, size: size(bytes) });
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

export async function openSpace(where, fresh = true) {
  if (fresh && pages.has('space')) reveal(pages.get('space').shown);
  const { page, result } = await look('space', where, fresh);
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
  const [width, height] = [Math.max(280, page.body.clientWidth - 36 || 360), 360];
  const map = el('div.map');
  layout(sizes, width, height).forEach(([x, y, w, h], i) => {
    const one = shown[i];
    const name = one ? one.item.name : t('t-rest', { n: rest.length });
    const folder = one?.item.kind === 'dir' && one.item.link == null;
    const box = el('button.' + (one ? kindOf(one.item) : 'rest'), {
      title: `${name}\n${size(sizes[i])}`, disabled: !one,
      onclick: () => (folder ? openSpace(one.item.path, false) : actions.show(one.item.path)),
    }, w > 54 && h > 34 && el('b', { dir: 'auto' }, name), w > 54 && h > 50 && el('span', { dir: 'auto' }, size(sizes[i])));
    // Padding would make a thin box wider than its share.
    if (w < 20 || h < 12) box.style.padding = 0;
    Object.assign(box.style, { left: `${(x / width) * 100}%`, top: `${(y / height) * 100}%`, width: `${(w / width) * 100}%`, height: `${(h / height) * 100}%` });
    map.append(box);
  });
  fill(page,
    el('div.sum', {}, el('div', {}, el('b', {}, size(result.bytes)), el('p', {}, path(where))),
      !isRoot(where) && button(t('up'), () => openSpace(parentOf(where), false))),
    all.length ? map : el('p.wait', {}, t('emptyFolder')),
    rest.length > 0 && !restShown && el('p.aside', {}, `${t('t-rest', { n: rest.length })}: ${size(restBytes)}`),
    result.closed > 0 && el('p.aside', {}, t('t-closed', { n: result.closed })),
    el('div.acts', {}, again(() => openSpace(where)), button(t('t-open'), () => actions.go(where))),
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
  if (pages.has('leftovers')) reveal(pages.get('leftovers').shown);
  const { page, result } = await look('leftovers', where);
  if (result) drawLeftovers(page, where, result);
}

function drawLeftovers(page, where, result) {
  // Dust like single __pycache__ folders only hides what matters.
  const items = result.items.filter(i => i.bytes >= 1e6);
  const old = i => Date.now() - i.used > MONTH;
  const total = items.reduce((sum, i) => sum + i.bytes, 0);
  const clean = button('', () => removeLeftovers(page, where, result, items.filter(i => picked.has(i.path))), '.danger');
  const update = () => {
    clean.textContent = t('t-clean', { size: size(items.filter(i => picked.has(i.path)).reduce((sum, i) => sum + i.bytes, 0)) });
    clean.disabled = !picked.size;
  };
  const { picked, nodes } = choices(items.map(i => ({ key: i.path, on: old(i), node: el('div', {},
    el('div.title', {}, el('b', { dir: 'auto' }, lastPart(i.project)), el('small', {}, lastPart(i.path)), el('span', {}, size(i.bytes))),
    el('p', {}, i.used ? t('t-used', { when: date(i.used) }) : t(`k-${i.kind}`)),
    i.unlisted && el('p.warn', {}, t('t-unlisted'))) })), update);
  update();
  fill(page,
    el('div.sum', {}, el('div', {}, el('b', {}, items.length ? t('t-can-go', { size: size(total) }) : t('t-nothing')), el('p', {}, path(where)))),
    items.length > 0 && el('p.aside', {}, t('t-leftovers')),
    nodes,
    el('div.acts', {}, again(() => openLeftovers(where)), items.length > 0 && clean),
  );
}

async function removeLeftovers(page, where, result, items) {
  const sure = await ask({
    title: t('t-clean-title', { n: items.length }), text: t(items.some(i => i.unlisted) ? 't-clean-list' : 't-clean-text'),
    list: items.map(i => i.path), code: true,
    buttons: [{ label: t('cancel'), value: false, style: 'main' }, { label: t('deleteDo'), value: true, style: 'danger' }],
  });
  if (!sure) return;
  toast(t('t-cleaning'));
  try {
    const { saved } = await call('look_remove', { paths: items.map(i => i.path) });
    toast(saved.length ? t('t-cleaned-list', { n: saved.length }) : t('t-cleaned'));
  } catch (error) {
    showError(error);
    actions.changed();
    return openLeftovers(where); // Nobody knows how far it came.
  }
  actions.changed();
  drawLeftovers(page, where, { ...result, items: result.items.filter(i => !items.includes(i)) });
}

/* ---------- what is there twice ---------- */

export async function openTwins(where) {
  if (pages.has('twins')) reveal(pages.get('twins').shown);
  const { page, result } = await look('twins', where);
  if (result) drawTwins(page, where, result);
}

function drawTwins(page, where, result) {
  const wasted = result.groups.reduce((sum, g) => sum + g.bytes * (g.items.length - 1), 0);
  const picked = new Map(); // path → bytes
  const remove = button('', async () => {
    const paths = [...picked.keys()];
    try {
      await call('trash', { paths });
      // Back to the list as it was, once the files are back.
      toast(t('trashed', { n: paths.length }), { label: t('undo'), run: async () => { await actions.undo(); drawTwins(page, where, result); } });
    } catch (error) {
      return showError(error);
    }
    actions.changed();
    // Looking at everything again would take as long as the first time.
    const groups = result.groups.map(g => ({ ...g, items: g.items.filter(i => !picked.has(i.path)) })).filter(g => g.items.length > 1);
    drawTwins(page, where, { ...result, groups, count: result.count - result.groups.length + groups.length });
  }, '.main');
  const update = () => {
    remove.textContent = t('t-trash', { n: picked.size, size: size([...picked.values()].reduce((a, b) => a + b, 0)) });
    remove.disabled = !picked.size;
  };
  update();
  const groups = result.groups.slice(0, 100).map(({ bytes, items }) => {
    const boxes = items.map(item => el('input', { type: 'checkbox', 'aria-label': item.path, onchange: event => {
      if (event.target.checked) picked.set(item.path, bytes);
      else picked.delete(item.path);
      // One of them always stays.
      const left = boxes.filter(b => !b.checked);
      for (const box of boxes) box.disabled = left.length === 1 && left[0] === box;
      update();
    } }));
    return el('div.twins', {}, el('div.title', {}, el('b', { dir: 'auto' }, items[0].name), el('span', {}, t('t-each', { n: items.length, size: size(bytes) }))),
      items.map((item, i) => el('div.choice', {}, boxes[i], el('div', {}, showFile(item.path)))));
  });
  fill(page,
    el('div.sum', {}, el('div', {}, el('b', {}, groups.length ? t('t-twice', { size: size(wasted) }) : t('t-no-twins')), el('p', {}, path(where)))),
    groups.length > 0 && el('p.aside', {}, t('t-twins')),
    groups,
    result.count > groups.length && el('p.aside', {}, t('b-more', { n: result.count - groups.length })),
    el('div.acts', {}, again(() => openTwins(where)), groups.length > 0 && remove),
  );
}

