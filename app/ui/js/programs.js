import { el } from './dom.js';
import { call } from './backend.js';
import { language, t } from './i18n.js';
import { closeLayer, menu, openBox, showError } from './dialogs.js';

/* Opening files with another program than the usual one. */
const persian = () => language() === 'fa';
const start = (paths, id, always = false) => call('open_with', { paths, id, always }).catch(showError);

/** A menu with the programs for the first file. All files are opened. */
export async function openWith(x, y, paths) {
  try {
    const { native, programs } = await call('programs', { path: paths[0], persian: persian() });
    if (native) return start(paths);
    menu(x, y, [
      ...programs.map(({ id, name, usual }) => ({ label: name, on: usual, run: () => start(paths, id) })),
      programs.length > 0 && null,
      { icon: 'find', label: t('o-other'), run: () => chooseProgram(paths) },
    ].filter(entry => entry === null || entry));
  } catch (error) {
    showError(error);
  }
}

/** Every program there is, for files that nobody claims. */
async function chooseProgram(paths) {
  const programs = await call('programs', { persian: persian() }).catch(showError) ?? [];
  const filter = el('input.field', { type: 'search', dir: 'auto', placeholder: t('o-find'), 'aria-label': t('o-find') });
  const always = el('input', { type: 'checkbox' });
  const list = el('div.c-list', { role: 'listbox', 'aria-label': t('o-with') });
  const run = id => {
    closeLayer();
    start(paths, id, always.checked);
  };
  const draw = () => {
    const text = filter.value.trim().toLowerCase();
    const found = programs.filter(p => p.name.toLowerCase().includes(text) || p.id.toLowerCase().includes(text));
    list.replaceChildren(...found.map(({ id, name }) => el('button', { role: 'option', title: id, onclick: () => run(id) }, el('span', { dir: 'auto' }, name))));
    if (!found.length) list.append(el('p', {}, t('o-none')));
  };
  filter.addEventListener('input', draw);
  for (const field of [filter, always]) {
    field.addEventListener('keydown', event => {
      if (event.key === 'Enter') list.querySelector('button')?.click();
    });
  }
  openBox(t('o-with'), el('div.programs', {}, filter, list, el('label.tick', {}, always, el('span', {}, t('o-always')))));
  draw();
  filter.focus();
}
