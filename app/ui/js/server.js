import { el } from './dom.js';
import { call } from './backend.js';
import { t, errorText } from './i18n.js';
import { closeLayer, openBox } from './dialogs.js';

/** Folders of another computer. `done(path)` gets the folder once it is there. */
export function openServer(done) {
  const field = (label, type, extra = {}) => {
    const input = el('input', { type, dir: 'ltr', spellcheck: false, ...extra });
    return { input, row: el('label.entry', {}, el('span', {}, t(label)), input) };
  };
  const address = field('s-address', 'text', { placeholder: 'sftp://192.168.1.10/home' });
  const user = field('s-user', 'text');
  const password = field('b-password', 'password', { autocomplete: 'off' });
  const note = el('div');
  const go = el('button.btn.main', { onclick: () => connect(false) }, t('connect'));
  const body = el('div.health.backup.server', {}, address.row, user.row, password.row, el('p', {}, t('s-text')), note,
    el('div.acts', {}, el('button.btn', { onclick: closeLayer }, t('cancel')), go));

  async function connect(trust) {
    go.disabled = true;
    note.replaceChildren(el('p.wait', {}, t('s-connecting')));
    try {
      const path = await call('connect', { address: address.input.value, user: user.input.value, password: password.input.value || null, trust });
      if (!body.isConnected) return;
      closeLayer();
      done(path);
    } catch (error) {
      if (error.code === 'unknown-server') {
        note.replaceChildren(el('div.problem', {}, el('b', {}, t('s-unknown')), el('pre', { dir: 'ltr' }, error.detail),
          el('button.btn', { onclick: () => connect(true) }, t('s-trust'))));
      } else {
        note.replaceChildren(el('div.problem', {}, el('b', {}, errorText(error)), error.code === 'no-answer' && error.detail && el('pre', { dir: 'ltr' }, error.detail)));
        if (/password|locked/.test(error.code)) password.input.select();
      }
    }
    go.disabled = false;
  }

  body.addEventListener('keydown', event => event.key === 'Enter' && event.target.tagName === 'INPUT' && !go.disabled && connect(false));
  openBox(t('connect-server'), body);
  address.input.focus();
}
