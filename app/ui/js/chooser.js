import { el } from './dom.js';
import { call } from './backend.js';
import { fileIcon, glyph } from './icons.js';
import { t, errorText } from './i18n.js';
import { closeLayer, openBox } from './dialogs.js';
import { allDisks, allPlaces, nameOf } from './sidebar.js';
import { baseName, parentOf } from './paths.js';

const SHOWN = 600; // Rows. In a larger folder one types a part of the name.

/** Lets the person walk to a folder, or with `files` also to a file.
 * Resolves to { path, dir }, or null. */
export function choose({ title, start, files = false }) {
  return new Promise(resolve => {
    let answer = null;
    let data = null; // The folder that is open.
    let file = null; // The file that is marked in it.
    let latest = 0;
    const places = el('nav.c-places');
    const crumbs = el('div.c-crumbs');
    const filter = el('input.field', { type: 'search', dir: 'auto', placeholder: t('c-filter'), 'aria-label': t('c-filter') });
    const list = el('div.c-list', { role: 'listbox', 'aria-label': title });
    const note = el('span.c-note', { role: 'status' });
    const pick = el('button.btn.main', { onclick: () => {
      answer = file ? { path: file.path, dir: false } : { path: data.path, dir: true };
      closeLayer();
    } });
    const fresh = el('button.btn', { onclick: () => name() }, t('newFolder'));

    const known = [...allPlaces().map(p => ({ icon: p.kind, label: t(p.kind), path: p.path })),
      ...allDisks().filter(d => d.path).map(d => ({ icon: d.network ? 'server' : 'disk', label: nameOf(d), path: d.path }))];
    const drawPlaces = () => places.replaceChildren(...known.map(p => el(`button${p.path === data?.path ? '.on' : ''}`, { title: p.label, onclick: () => open(p.path) },
      glyph(p.icon), el('span', { dir: 'auto' }, p.label))));

    function drawPick() {
      const where = file?.name ?? (baseName(data?.path ?? '') || t('root'));
      pick.textContent = t('c-pick', { name: where.length > 28 ? `${where.slice(0, 27)}…` : where });
      pick.disabled = !data;
    }

    function drawList() {
      const text = filter.value.trim().toLowerCase();
      // Hidden ones matter when rules are made, not when a place is looked for.
      const items = data.items.filter(i => (files || (i.kind === 'dir' && !i.hidden)) && i.name.toLowerCase().includes(text));
      items.sort((a, b) => (b.kind === 'dir') - (a.kind === 'dir'));
      const row = item => el(`button${item.hidden ? '.hid' : ''}`, { role: 'option', 'aria-selected': String(item === file), onclick: event => {
        if (item.kind === 'dir') return open(item.path);
        file = item === file ? null : item;
        for (const node of list.children) node.setAttribute('aria-selected', String(!!file && node === event.currentTarget));
        drawPick();
      } }, el('i', {}, fileIcon(item)), el('span', { dir: 'auto' }, item.name), item.kind === 'dir' && glyph('forward', 'flip'));
      list.replaceChildren(...items.slice(0, SHOWN).map(row));
      if (!items.length) list.append(el('p', {}, t(files ? 'emptyFolder' : 'c-no-folders')));
      note.textContent = items.length > SHOWN ? t('c-more', { n: SHOWN }) : '';
    }

    function draw() {
      const shown = data.crumbs.slice(-5);
      crumbs.replaceChildren(...shown.flatMap((c, i) => [i > 0 && glyph('forward', 'flip'),
        el('button', { dir: 'auto', onclick: () => open(c.path) }, c.path === '/' ? t('root') : c.name)]).filter(Boolean));
      filter.value = '';
      drawPlaces();
      drawList();
      drawPick();
      list.scrollTop = 0;
    }

    async function open(path) {
      const mine = ++latest;
      try {
        const next = await call('list', { path });
        if (mine !== latest) return;
        [data, file] = [next, null];
        draw();
      } catch (error) {
        if (mine !== latest) return;
        // The suggested place may not exist yet: begin as close to it as possible.
        if (!data) return open(parentOf(path) === path ? known[0].path : parentOf(path));
        note.textContent = errorText(error);
      }
    }

    /** A new folder is named in the list, and then opened. */
    function name() {
      if (!data || list.querySelector('input')) return;
      const input = el('input.field', { type: 'text', dir: 'auto', value: t('newFolderName'), 'aria-label': t('newFolderName') });
      const row = el('div.c-new', {}, el('i', {}, fileIcon({ kind: 'dir' })), input, el('button.btn', { onclick: () => make() }, t('c-make')));
      const make = async () => {
        try {
          await open(await call('new_folder', { path: data.path, name: input.value.trim() }));
        } catch (error) {
          note.textContent = errorText(error);
        }
      };
      input.addEventListener('keydown', e => {
        if (e.key === 'Enter') make();
        if (e.key === 'Escape') { e.stopPropagation(); row.remove(); }
      });
      list.prepend(row);
      list.scrollTop = 0;
      input.select();
      input.focus();
    }

    filter.addEventListener('input', () => data && drawList());
    openBox(title, el('div.chooser', {}, places, el('div.c-main', {}, el('div.c-top', {}, crumbs, filter), list,
      el('div.acts', {}, fresh, note, el('button.btn', { onclick: closeLayer }, t('cancel')), pick))), () => resolve(answer));
    drawPick();
    open(start || known[0].path);
  });
}

/** A field for a path, with a button that opens the window above.
 * `changed(path, picked)` is told when the person has chosen or typed one. */
export function pathField(label, value, { files = false, start = () => '', changed = () => {} } = {}) {
  const input = el('input', { type: 'text', dir: 'ltr', value, spellcheck: false });
  const browse = el('button.btn', { type: 'button', onclick: async () => {
    const found = await choose({ title: t(label), start: input.value.trim() || start(), files });
    if (!found) return;
    input.value = found.path;
    input.typed = true;
    input.dispatchEvent(new Event('input'));
    changed(found.path, true);
  } }, t('c-browse'));
  input.addEventListener('change', () => changed(input.value.trim()));
  return { input, row: el('div.entry.browse', {}, el('label', {}, el('span', {}, t(label)), input), browse) };
}
