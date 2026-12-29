import { el } from './dom.js';
import { call } from './backend.js';
import { t } from './i18n.js';
import { ask, showError } from './dialogs.js';
import { baseName } from './paths.js';

/* Taking archives apart. The work itself is a job, with a card like a copy. */
const PACKED = /.\.(zip|jar|apk|cbz|rar|cbr|7z|cb7|tar|tgz|gz|tbz2?|bz2|txz|xz|tzst|zst)$/i;

export const isPacked = item => item.kind !== 'dir' && PACKED.test(item.name);

/** Without `to` everything arrives beside its archive. */
export async function unpack(paths, to = null) {
  for (const path of paths) await call('unpack', { path, to }).catch(showError);
}

let asking = Promise.resolve();

/** The end of such a job. True when only a password was missing, which is asked for. */
export function wantsPassword({ label, archive, problems }) {
  const code = problems[0]?.code;
  if (label !== 'unpack' || !['locked', 'wrong-password'].includes(code)) return false;
  // One question after the other, for several archives.
  asking = asking.then(() => again(archive, code === 'wrong-password')).catch(showError);
  return true;
}

async function again({ path, to }, wrong) {
  const input = el('input', { type: 'password', dir: 'ltr', autocomplete: 'off' });
  const sure = await ask({
    title: t('u-password', { name: baseName(path) }), text: wrong ? t('e-wrong-password') : '',
    body: el('label.entry', {}, el('span', {}, t('b-password')), input),
    buttons: [{ label: t('cancel'), value: false }, { label: t('u-do'), value: true, style: 'main' }],
  });
  if (sure && input.value) await call('unpack', { path, to, password: input.value });
}
