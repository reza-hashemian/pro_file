import { el } from './dom.js';
import { call } from './backend.js';
import { t } from './i18n.js';
import { baseName, isInside } from './paths.js';
import { choose, pathField } from './chooser.js';
import { showError } from './dialogs.js';

/* Backup rules as pages with boxes to tick. Everything here ends up as text in the
 * rules file, and only the lines that change are written. */

const REBUILT = [['python-venv', '.venv, venv'], ['node', 'node_modules'], ['next', '.next'], ['rust', 'target'], ['pycache', '__pycache__'], ['cachedir', 'CACHEDIR.TAG']];
const JUNK = [
  ['logs', ['*.log']], ['temp', ['*.tmp', '*.temp']], ['old', ['*.bak', '*.old']], ['partial', ['*.part', '*.crdownload']],
  ['system', ['Thumbs.db', 'desktop.ini', '.DS_Store']], ['caches', ['**/.cache/**']], ['editor', ['**/.idea/**', '**/.vscode/**']],
  ['output', ['**/dist/**', '**/build/**']], ['git', ['**/.git/**']],
  ['iso', ['*.iso']], ['films', ['*.mp4', '*.mkv', '*.mov', '*.avi']], ['archives', ['*.zip', '*.rar', '*.7z', '*.gz']],
];
const KEEP = [['env', ['.env*']], ['sqlite', ['*.sqlite']], ['db', ['*.db', '*.sqlite3']], ['keys', ['*.pem', '*.key', 'id_rsa', 'id_ed25519']]];
const EXAMPLES = ['*.db', 'notes.txt', '/big.iso', 'app/data/**', '**/raw/*.mov', '*.{pdf,bak}', '[[]01]-notes/**'];
const METHODS = ['hash', 'sample', 'size+mtime', 'size', 'skip'];

const ltr = text => el('bdi', { dir: 'ltr' }, text);
const button = (label, onclick, style = '') => el(`button.btn${style}`, { type: 'button', onclick }, t(label));

/** Patterns in one line. Those with spaces are put in quotes. */
const lineOf = patterns => patterns.map(p => (/\s/.test(p) ? `"${p}"` : p)).join(' ');
const patternsOf = line => (line.match(/"[^"]+"|\S+/g) ?? []).map(p => p.replace(/^"|"$/g, ''));

/** `cache/` is how people write a folder. */
function complete(pattern) {
  if (!pattern.endsWith('/')) return pattern;
  const name = pattern.replace(/\/+$/, '');
  return name.includes('/') ? `${name}/**` : `**/${name}/**`;
}

/** The pattern for exactly this file or folder. Paths in the window escape bytes with `%`. */
export function patternFor(rel, dir) {
  const plain = rel.replaceAll('\\', '/').replace(/[?*[\]{}]/g, c => `[${c}]`);
  return `/${plain.replace(/%([0-9A-F]{2})/g, (_, hex) => (hex === '25' ? '%' : '*'))}${dir ? '/**' : ''}`;
}

/**
 * Shows the pages. `draft` is { text, step } and always holds the newest text.
 * `steps` are the pages to show, `acts` makes the buttons below them, and `test`
 * the page that tries the rules.
 */
export async function showRules(place, draft, { steps, acts, test, head, home }) {
  let { rules } = await call('backup_edit', { text: draft.text }); // Broken rules end here.
  let turn = Promise.resolve();
  const note = el('div');

  /** Changes one after the other, however fast somebody ticks. */
  const change = (edit, again = false) => {
    turn = turn.then(async () => {
      const next = structuredClone(rules);
      edit(next);
      try {
        const made = await call('backup_edit', { text: draft.text, rules: next });
        [draft.text, rules] = [made.text, made.rules];
        note.replaceChildren();
        if (again) draw();
      } catch (error) {
        draw();
        note.replaceChildren(el('div.problem', {}, el('b', {}, t('q-refused')), el('pre', { dir: 'ltr' }, error.detail)));
      }
    });
    return turn;
  };

  const tick = (on, title, small, set) => el('label.tick', {},
    el('input', { type: 'checkbox', checked: on, onchange: e => set(e.target.checked) }), el('span', {}, title), small && el('small', {}, ltr(small)));

  /** Boxes that put patterns into a list of the rules and take them out. */
  const group = (list, known) => el('div.ticks', {}, known.map(([key, patterns]) => {
    const on = patterns.every(p => rules.ignore[list].includes(p));
    return tick(on, t(`q-${key}`), patterns.join('  '), want => change(next => {
      const rest = next.ignore[list].filter(p => !patterns.includes(p));
      next.ignore[list] = want ? [...rest, ...patterns] : rest;
    }));
  }));

  /** The patterns that have no box, to remove and to add. */
  const own = (list, known) => {
    const boxed = known.flatMap(([, patterns]) => (patterns.every(p => rules.ignore[list].includes(p)) ? patterns : []));
    const input = el('input', { type: 'text', dir: 'ltr', placeholder: '*.raw', spellcheck: false, 'aria-label': t(`q-own-${list}`) });
    const add = patterns => patterns.length && change(next => {
      next.ignore[list] = [...new Set([...next.ignore[list], ...patterns])];
    }, true);
    const typed = () => add(patternsOf(input.value).map(complete));
    input.addEventListener('keydown', e => e.key === 'Enter' && typed());
    const pick = async () => {
      const { source } = rules;
      const found = await choose({ title: t('q-pick'), start: home?.() ?? source, files: true });
      if (!found) return;
      const base = home?.() ?? source;
      if (!isInside(found.path, base) || found.path === base) return showError({ code: 'outside' });
      add([patternFor(found.path.slice(base.length).replace(/^[\\/]+/, ''), found.dir)]);
    };
    return [
      el('div.chips', {}, rules.ignore[list].filter(p => !boxed.includes(p)).map(p => el('span.chip', {}, ltr(p),
        el('button', { type: 'button', title: t('q-remove'), 'aria-label': `${t('q-remove')} ${p}`, onclick: () => change(next => {
          next.ignore[list] = next.ignore[list].filter(other => other !== p);
        }, true) }, '×')))),
      el('div.adder', { 'data-list': list }, input, button('q-add', typed), (home === undefined || home()) && button('q-pick-short', pick)),
    ];
  };

  const options = (value, all, label, set) => el('select', { onchange: e => set(e.target.value) },
    all.map(one => el('option', { value: one, selected: one === value }, t(`${label}-${one}`))));
  const line = (label, control, hint) => el('label.setting', {}, el('span', {}, t(label), hint && el('small', {}, t(hint))), control);

  const PAGES = {
    where() {
      const put = (key, value) => value && change(next => {
        if (key === 'source') next.source = value;
        else next.destination = { path: value };
      });
      const from = pathField('b-source', rules.source, { changed: value => put('source', value) });
      const to = rules.destination.disk
        ? pathField('b-dest', `${rules.destination.disk}: ${rules.destination.path}`, { changed: value => put('to', value) })
        : pathField('b-dest', rules.destination.path, { changed: value => put('to', value) });
      const name = el('input', { type: 'text', dir: 'auto', value: rules.name, disabled: !!draft.id, onchange: () => name.value.trim() && change(next => { next.name = name.value.trim(); }) });
      return [from.row, el('label.entry', {}, el('span', {}, t('b-name')), name), to.row];
    },
    what: () => [
      el('h4', {}, t('q-rebuilt')), el('p.hint', {}, t('q-rebuilt-text')),
      el('div.ticks', {}, REBUILT.map(([kind, folder]) => tick(rules.ignore.rebuildable.includes(kind), t(`k-${kind}`), folder, want => change(next => {
        const rest = next.ignore.rebuildable.filter(k => k !== kind);
        next.ignore.rebuildable = want ? [...rest, kind] : rest;
      })))),
      el('h4', {}, t('q-junk')), el('p.hint', {}, t('q-junk-text')), group('not_needed', JUNK),
      el('div.ticks.one', {}, tick(rules.ignore.gitignore, t('q-gitignore'), null, want => change(next => { next.ignore.gitignore = want; }))),
      line('q-vm', options(rules.ignore.vm_images, ['ask', 'copy', 'skip'], 'q-vm', value => change(next => { next.ignore.vm_images = value; }))),
      el('h4', {}, t('q-own-not_needed')), own('not_needed', JUNK),
      el('h4', {}, t('q-keep')), el('p.hint', {}, t('q-keep-text')), group('always_keep', KEEP),
      el('h4', {}, t('q-own-always_keep')), own('always_keep', KEEP),
      el('details.lesson', {}, el('summary', {}, t('q-lesson')),
        el('table', {}, el('tbody', {}, EXAMPLES.map((p, i) => el('tr', {}, el('td', {}, el('code', { dir: 'ltr' }, p)), el('td', {}, t(`q-example-${i + 1}`)))))),
        el('p', {}, t('q-lesson-folder')), el('p', {}, t('q-lesson-order')), el('p', {}, t('q-lesson-file'))),
    ],
    compare: () => [
      ...rules.compare.map((group, i) => {
        const input = el('input', { type: 'text', dir: 'ltr', value: lineOf(group.match), 'aria-label': t('q-files') });
        input.addEventListener('change', () => change(next => {
          const patterns = patternsOf(input.value).map(complete);
          if (patterns.length) next.compare[i].match = patterns;
          else next.compare.splice(i, 1);
        }, true));
        return el('div.group', {}, input, options(group.by, METHODS, 'q-by', value => change(next => { next.compare[i].by = value; })),
          el('button.btn', { type: 'button', title: t('q-remove'), 'aria-label': t('q-remove'), onclick: () => change(next => { next.compare.splice(i, 1); }, true) }, '×'));
      }),
      el('div.group.rest', {}, el('span', {}, t(rules.compare.length ? 'q-rest' : 'q-all')), el('span', {}, t('q-by-size+mtime'))),
      el('div.acts', {}, button('q-add-group', () => change(next => { next.compare.push({ match: ['*.raw'], by: 'sample' }); }, true))),
      el('p.hint', {}, t('q-compare-order')),
    ],
    old: () => [
      line('q-replaced', options(rules.safety.replaced, ['versions', 'overwrite'], 'q-replaced', value => change(next => { next.safety.replaced = value; }))),
      line('q-gone', options(rules.safety.gone_from_src, ['archive', 'leave', 'delete'], 'q-gone', value => change(next => { next.safety.gone_from_src = value; }, true))),
      rules.safety.gone_from_src === 'delete' && el('div.problem', {}, el('b', {}, t('q-gone-warning'))),
      line('q-days', el('input', { type: 'number', min: 0, max: 3650, value: rules.safety.keep_days, onchange: e => change(next => {
        next.safety.keep_days = Math.max(0, Math.min(3650, Math.round(Number(e.target.value)) || 0));
      }, true) }), 'q-days-text'),
    ],
    try: () => test(draft, () => rules),
  };

  function draw() {
    const { scrollTop } = place;
    const at = Math.max(0, steps.indexOf(draft.step));
    draft.step = steps[at];
    const go = step => async () => {
      document.activeElement?.blur(); // What was just typed counts.
      await turn;
      draft.step = step;
      draw();
      place.scrollTop = 0;
    };
    const parts = [
      ...head?.(rules) ?? [],
      el('div.steps', { role: 'tablist' }, steps.map((step, i) => el('button', { type: 'button', role: 'tab', 'aria-selected': String(i === at), onclick: go(step) },
        el('i', {}, String.fromCodePoint((document.documentElement.lang === 'fa' ? 0x6f1 : 0x31) + i)), el('span', {}, t(`q-step-${step}`))))),
      el('p.guide', {}, t(`q-guide-${steps[at]}`)),
      ...PAGES[steps[at]](),
      note,
      el('div.acts', {}, at > 0 && button('q-back', go(steps[at - 1])), at < steps.length - 1 && button('q-next', go(steps[at + 1])),
        acts(async run => { document.activeElement?.blur(); await turn; await run(note); })),
    ];
    place.replaceChildren(...parts.flat(3).filter(Boolean));
    place.scrollTop = scrollTop;
  }
  draw();
}

