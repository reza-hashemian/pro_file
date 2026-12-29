import { el } from './dom.js';
import { call } from './backend.js';
import { t } from './i18n.js';
import { ask, showError } from './dialogs.js';

export const COLORS = ['red', 'orange', 'yellow', 'green', 'blue', 'purple', 'gray'];
const SWATCHES = ['#e5484d', '#ff7a45', '#d9a400', '#7cb518', '#12908e', '#0aa5d8', '#4a6cf7', '#8a63d8', '#d6409f', '#a0643c', '#5f6b7a', '#1d1d1f'];
let own = []; // { name, color } of the tags the person made.

export async function loadTags() {
  own = await call('tag_own').catch(() => own);
}

export const allTags = () => [...COLORS, ...own.map(tag => tag.name)];
export const isOwn = tag => !COLORS.includes(tag);
export const tagName = tag => (isOwn(tag) ? tag : t(`tag-${tag}`));

/** A dot in the colour of the tag. */
export function dot(kind, tag, props = {}) {
  const node = el(`${kind}.tag`, { title: tagName(tag), 'aria-label': tagName(tag), ...props });
  if (isOwn(tag)) node.style.setProperty('--tag', own.find(o => o.name === tag)?.color ?? '#98989f');
  else node.classList.add(tag);
  return node;
}

/** Makes a tag, or gives an own one another colour. Resolves to its name. */
export async function editTag(old) {
  const before = own.find(o => o.name === old);
  const name = el('input', { type: 'text', dir: 'auto', maxLength: 40, value: old ?? '', disabled: !!old, 'aria-label': t('tag-name') });
  const color = el('input', { type: 'color', value: before?.color ?? SWATCHES[own.length % SWATCHES.length], title: t('tag-color'), 'aria-label': t('tag-color') });
  const mark = () => { for (const b of row.children) b.classList.toggle('on', b.dataset.color === color.value); };
  const row = el('div.swatches', {}, SWATCHES.map(value => {
    const button = el('button.tag', { type: 'button', 'data-color': value, 'aria-label': value, onclick: () => { color.value = value; mark(); } });
    button.style.setProperty('--tag', value);
    return button;
  }));
  color.addEventListener('input', mark);
  mark();
  const sure = await ask({
    title: t(old ? 'tag-edit' : 'tag-new'),
    body: el('div', {}, el('label.entry', {}, el('span', {}, t('tag-name')), name), el('div.pick-color', {}, row, color)),
    buttons: [{ label: t('cancel'), value: false }, { label: t(old ? 'b-save' : 'tag-make'), value: true, style: 'main' }],
  });
  if (!sure) return null;
  const wanted = name.value.trim();
  try {
    own = await call('tag_make', { name: wanted, color: color.value });
    return own.find(o => o.name.toLowerCase() === wanted.toLowerCase())?.name ?? null;
  } catch (error) {
    showError(error);
    return null;
  }
}

export async function forgetTag(tag) {
  const sure = await ask({
    title: t('tag-forget-title', { name: tag }), text: t('tag-forget-text'),
    buttons: [{ label: t('cancel'), value: false }, { label: t('tag-forget'), value: true, style: 'danger' }],
  });
  if (!sure) return false;
  try {
    own = await call('tag_forget', { name: tag });
    return true;
  } catch (error) {
    showError(error);
    return false;
  }
}
