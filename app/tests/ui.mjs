// Drives the real interface in headless Chrome with real mouse and keyboard events.
// Usage: node app/tests/ui.mjs <bridge program> <empty work folder> [only checks with this text]
// Everything happens in a made-up home folder; the trash is private too.
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const [bridgeProgram, workArg, only = ''] = process.argv.slice(2);
const work = fs.realpathSync(workArg);
if (fs.readdirSync(work).length) throw new Error(`${work} is not empty`);
const home = path.join(work, 'home');
const shots = path.join(work, 'shots');
const ui = path.join(import.meta.dirname, '../ui');

/* ---------- made-up files ---------- */
const at = (...p) => path.join(home, ...p);
const write = (name, text = name) => { fs.mkdirSync(path.dirname(at(name)), { recursive: true }); fs.writeFileSync(at(name), text); };
fs.mkdirSync(shots);
for (const d of ['Documents', 'Downloads', 'Pictures', 'Music', 'Videos', 'Desktop', 'پروژه‌ها', '.config', 'inbox']) fs.mkdirSync(at(d), { recursive: true });
fs.writeFileSync(at('.config/user-dirs.dirs'), ['DESKTOP:Desktop', 'DOCUMENTS:Documents', 'DOWNLOAD:Downloads', 'PICTURES:Pictures', 'MUSIC:Music', 'VIDEOS:Videos', 'TEMPLATES:Templates']
  .map(l => l.split(':')).map(([k, v]) => `XDG_${k}_DIR="$HOME/${v}"`).join('\n'));
write('گزارش ماهانه.txt', 'سلام\nاین یک گزارش است.\nLine three');
write('main.rs', 'fn main() {\n    println!("hi");\n}\n');
write('<img src=x onerror=window.hacked=1>.txt');
write('movie.mp4', 'not really');
write('song.mp3', 'not really');
write('archive.zip', 'x'.repeat(5000));
write('.hidden-file');
write('Documents/a.txt', 'new a');
write('Documents/b.txt', 'b');
write('inbox/a.txt', 'old a');
write('پروژه‌ها/pro-file/src/lib.rs', '// lib');
write('پروژه‌ها/pro-file/Cargo.toml', '[package]');
write('پروژه‌ها/pro-file/package.json', '{}');
write('پروژه‌ها/pro-file/node_modules/lib.rs', 'skip me');
for (let i = 1; i <= 50000; i++) fs.closeSync(fs.openSync((i === 1 && fs.mkdirSync(at('many')), at('many', `فایل ${i}.txt`)), 'w'));
for (let i = 1; i <= 4; i++) execFileSync('convert', ['-size', '900x600', `gradient:hsl(${i * 80},70%,60%)-hsl(${i * 80 + 60},80%,30%)`, at('Pictures', `عکس ${i}.png`)]);
execFileSync('convert', ['-size', '600x900', 'plasma:tomato-steelblue', at('photo.jpg')]);
fs.mkdirSync(at('films'));
execFileSync('ffmpeg', ['-v', 'error', '-threads', '1', '-f', 'lavfi', '-i', 'color=red:s=320x180:d=2', '-pix_fmt', 'yuv420p', at('films/red.mp4')]);
execFileSync('convert', ['-size', '300x400', 'xc:lightgreen', at('films/paper.pdf')]);
write('films/broken.mkv', 'not a film');
write('Templates/نامه.txt', 'با سلام');

/* ---------- programs ---------- */
const env = { ...process.env, HOME: home, XDG_CONFIG_HOME: at('.config'), XDG_DATA_HOME: path.join(work, 'data'), TMPDIR: work,
  // The real desktop must not notice any of this.
  DBUS_SESSION_BUS_ADDRESS: `unix:path=${path.join(work, 'no-bus')}` };
fs.mkdirSync(env.XDG_DATA_HOME);
const firstMatch = (stream, pattern) => new Promise((ok, no) => {
  let all = '';
  stream.on('data', d => { all += d; const m = all.match(pattern); if (m) ok(m[1]); });
  stream.on('end', () => no(new Error(`ended: ${all}`)));
});
const bridge = spawn(bridgeProgram, [ui, home], { env, stdio: ['ignore', 'pipe', 'inherit'] });
const address = await firstMatch(bridge.stdout, /(http:\S+)\n/);
const chrome = spawn('google-chrome', ['--headless=new', '--remote-debugging-port=0', `--user-data-dir=${path.join(work, 'chrome')}`, '--no-first-run',
  '--no-default-browser-check', '--disable-extensions', '--disable-background-networking', '--window-size=1120,700', 'about:blank'],
{ stdio: ['ignore', 'ignore', 'pipe'] });
const stop = () => { chrome.kill(); bridge.kill(); };
process.on('exit', stop);
const port = await firstMatch(chrome.stderr, /ws:\/\/127\.0\.0\.1:(\d+)/);
const debugging = port;
const page = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).find(p => p.type === 'page');
const socket = new WebSocket(page.webSocketDebuggerUrl);
await new Promise(r => { socket.onopen = r; });
const waiting = new Map();
const errors = [];
let calls = 0;
socket.onmessage = ({ data }) => {
  const m = JSON.parse(data);
  if (m.id) { waiting.get(m.id)(m); waiting.delete(m.id); }
  if (m.method === 'Runtime.exceptionThrown') errors.push(m.params.exceptionDetails.exception?.description ?? m.params.exceptionDetails.text);
  if (m.method === 'Runtime.consoleAPICalled' && m.params.type === 'error') errors.push(m.params.args.map(a => a.description ?? a.value).join(' '));
};
const cdp = (method, params = {}) => new Promise((ok, no) => {
  const id = ++calls;
  waiting.set(id, m => (m.error ? no(new Error(`${method}: ${m.error.message}`)) : ok(m.result)));
  socket.send(JSON.stringify({ id, method, params }));
});
await cdp('Runtime.enable');
await cdp('Page.enable');
await cdp('Emulation.setDeviceMetricsOverride', { width: 1120, height: 700, deviceScaleFactor: 1, mobile: false });

/* ---------- hands and eyes ---------- */
const sleep = ms => new Promise(r => setTimeout(r, ms));
const js = async code => {
  const r = await cdp('Runtime.evaluate', { expression: code, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
  return r.result.value;
};
const until = async (test, what, ms = 6000) => {
  const end = Date.now() + ms;
  let last;
  while (Date.now() < end) {
    last = typeof test === 'string' ? await js(test) : await test();
    if (last) return last;
    await sleep(25);
  }
  throw new Error(`waited in vain for: ${what ?? test}`);
};
const Q = JSON.stringify;
const ALT = 1, CTRL = 2, SHIFT = 8;
const mouse = (type, [x, y], more = {}) => cdp('Input.dispatchMouseEvent', { type, x, y, button: 'left', ...more });
const spot = async code => {
  const p = await until(`(() => { const n = ${code}; if (!n) return null; if (n.closest?.('.health, .cell')) n.scrollIntoView({ block: 'nearest' }); const r = n.getBoundingClientRect(); return r.width ? [r.x + r.width / 2, r.y + r.height / 2] : null; })()`, code);
  return p;
};
const cell = name => `[...document.querySelectorAll('.cell')].filter(c => c.querySelector('.name')?.textContent === ${Q(name)}).at(-1)?.querySelector('.pic')`;
const labelled = (selector, text) => `[...document.querySelectorAll(${Q(selector)})].find(n => n.textContent.replace(/[\u2066-\u2069]/g, '').includes(${Q(text)}))`;
const inGit = text => until(labelled('.git', text) + ' != null', text, 10000);
const click = async (code, { mods = 0, count = 1, button = 'left' } = {}) => {
  const p = Array.isArray(code) ? code : await spot(code);
  await mouse('mouseMoved', p, { button: 'none', modifiers: mods });
  for (let i = 1; i <= count; i++) {
    await mouse('mousePressed', p, { button, modifiers: mods, clickCount: i });
    await mouse('mouseReleased', p, { button, modifiers: mods, clickCount: i });
  }
};
const drag = async (from, to, { mods = 0, hold = 0, drop = true } = {}) => {
  const a = Array.isArray(from) ? from : await spot(from);
  const b = Array.isArray(to) ? to : await spot(to);
  await mouse('mousePressed', a, { clickCount: 1 });
  for (let i = 1; i <= 6; i++) await mouse('mouseMoved', [a[0] + (b[0] - a[0]) * i / 6, a[1] + (b[1] - a[1]) * i / 6], { buttons: 1, modifiers: mods });
  if (hold) await sleep(hold);
  if (drop) await mouse('mouseReleased', b, { modifiers: mods, clickCount: 1 });
};
const CODES = { Enter: 13, Escape: 27, Delete: 46, F2: 113, F5: 116, ArrowDown: 40, ArrowUp: 38, ArrowLeft: 37, ArrowRight: 39, End: 35, Home: 36, Backspace: 8, ' ': 32, Tab: 9 };
/** key('Ctrl+C'), key('F2'). `as` is what the key types in the current layout. */
const key = async (name, as) => {
  const parts = name.split(/\+(?=.)/);
  const k = parts.pop();
  const modifiers = parts.reduce((n, p) => n | { Ctrl: CTRL, Shift: SHIFT, Alt: ALT }[p], 0);
  const letter = /^[A-Z]$/.test(k);
  const event = { modifiers, key: as ?? (letter ? k.toLowerCase() : k), code: letter ? `Key${k}` : /^\d$/.test(k) ? `Digit${k}` : k === ' ' ? 'Space' : k, windowsVirtualKeyCode: CODES[k] ?? k.charCodeAt(0) };
  const text = !modifiers && (letter || k === ' ') ? event.key : k === 'Enter' ? '\r' : undefined;
  await cdp('Input.dispatchKeyEvent', { type: text ? 'keyDown' : 'rawKeyDown', text, ...event });
  await cdp('Input.dispatchKeyEvent', { type: 'keyUp', ...event });
};
const type = text => cdp('Input.insertText', { text });
const shot = async name => fs.writeFileSync(path.join(shots, `${name}.png`), Buffer.from((await cdp('Page.captureScreenshot')).data, 'base64'));
const chosen = () => js(`[...document.querySelectorAll('.cell.sel .name')].map(n => n.textContent)`);
const has = name => fs.existsSync(at(name));
const title = () => js(`document.querySelector('#crumbs button:last-of-type')?.textContent`);
const inFolder = name => until(async () => (await title()) === name, `folder ${name}`);
const goHome = async () => { await click(`document.querySelector('#places .place')`); await inFolder('home'); };
const quiet = () => until(`!document.querySelector('.job, #layer > *')`, 'nothing on top');
const expect = (value, message) => { if (!value) throw new Error(message); };
const same = (a, b) => expect(Q(a) === Q(b), `${Q(a)} is not ${Q(b)}`);

let good = 0;
const bad = [];
const check = async (name, run) => {
  if (!only.split('|').some(part => name.includes(part)) && !name.startsWith('home opens')) return;
  const from = Date.now();
  try {
    await run();
    good++;
    console.log(`ok    ${name} (${Date.now() - from} ms)`);
  } catch (error) {
    bad.push(name);
    if (errors.length) console.log(`      in the window: ${errors.at(-1).slice(0, 600)}`);
    console.log(`FAIL  ${name}\n      ${error.message}`);
    await shot(`fail-${bad.length}`);
    await key('Escape'); await key('Escape');
    await goHome().catch(() => {});
  }
};

const options = async text => { await click(`document.querySelector('[data-icon=gear]')`); await click(labelled('.menu button', text)); };

/* ---------- checks ---------- */
await cdp('Page.navigate', { url: address });

await check('home opens with places, disks and files', async () => {
  await until(cell('main.rs') + ' != null');
  await inFolder('home');
  expect(await js(`document.querySelectorAll('.place').length`) >= 9, 'places are missing');
  expect(await js(`document.documentElement.dir`) === 'rtl', 'not right to left');
  expect(!await js(`!!${cell('.hidden-file')}`), 'hidden file is shown');
  expect(await js(`document.querySelector('.cell .name').textContent`) !== 'archive.zip', 'folders are not first');
  await until(`${cell('photo.jpg')}.querySelector('img')?.naturalWidth > 0`, 'thumbnail');
  await shot('01-home-fa');
});
await check('file names are never run as HTML', async () => {
  expect(!await js('window.hacked') && await js(`!!${cell('<img src=x onerror=window.hacked=1>.txt')}`), 'name was interpreted');
});
await check('fa and en have the same texts', async () => same(await js(`import('/js/i18n.js').then(m => m.missingKeys())`), []));
await check('click, Ctrl+click, Shift+click', async () => {
  await click(cell('main.rs'));
  same(await chosen(), ['main.rs']);
  await click(cell('movie.mp4'), { mods: CTRL });
  same((await chosen()).sort(), ['main.rs', 'movie.mp4']);
  await click(cell('main.rs'));
  await click(cell('song.mp3'), { mods: SHIFT });
  expect((await chosen()).length >= 3, 'range is too small');
});
await check('rubber band', async () => {
  const [x, y] = await spot(cell('archive.zip'));
  await key('Escape');
  const box = await js(`(() => { const r = document.querySelector('.scroll').getBoundingClientRect(); return [r.x, r.y, r.right, r.bottom]; })()`);
  await drag([box[0] + 14, box[3] - 8], [x + 40, y - 30], { drop: false });
  await shot('02-band');
  expect((await chosen()).length > 1, 'nothing was caught');
  await mouse('mouseReleased', [x + 40, y - 30]);
  expect(!await js(`!!document.querySelector('.band')`), 'the band stayed');
});
await check('double click, back, forward, up', async () => {
  await click(cell('پروژه‌ها'), { count: 2 });
  await inFolder('پروژه‌ها');
  await click(cell('pro-file'), { count: 2 });
  await inFolder('pro-file');
  await click(`document.querySelector('[data-icon=back]')`);
  await inFolder('پروژه‌ها');
  await click(`document.querySelector('[data-icon=forward]')`);
  await inFolder('pro-file');
  await click(`document.querySelector('[data-icon=up]')`);
  await inFolder('پروژه‌ها');
  await until(async () => Q(await chosen()) === Q(['pro-file']), 'the folder we came from is selected');
  await goHome();
});
await check('arrow keys follow the reading direction; typing jumps', async () => {
  await click(cell('main.rs'));
  const names = await js(`[...document.querySelectorAll('.cell')].sort((a, b) => a.dataset.i - b.dataset.i).map(c => c.querySelector('.name').textContent)`);
  await key('ArrowLeft');
  same(await chosen(), [names[names.indexOf('main.rs') + 1]]);
  await key('ArrowRight');
  same(await chosen(), ['main.rs']);
  await key('S');
  same(await chosen(), ['song.mp3']);
});
await check('new folder, name typed in place', async () => {
  await click(`document.querySelector('[data-icon=plus]')`);
  await until(`document.activeElement.className === 'rename'`, 'the name field');
  await type('پوشهٔ من');
  await shot('03-rename');
  await key('Enter');
  await until(() => has('پوشهٔ من'), 'folder on disk');
  await until(async () => Q(await chosen()) === Q(['پوشهٔ من']), 'selected');
});
await check('F2 selects the name without its ending; undo', async () => {
  await click(cell('main.rs'));
  await key('F2');
  await until(`document.activeElement.className === 'rename'`);
  same(await js(`[document.activeElement.selectionStart, document.activeElement.selectionEnd]`), [0, 4]);
  await type('start');
  await key('Enter');
  await until(() => has('start.rs') && !has('main.rs'), 'renamed');
  await until(`!!${cell('start.rs')}`);
  await key('Ctrl+Z');
  await until(() => has('main.rs') && !has('start.rs'), 'undone');
  await until(`!!${cell('main.rs')}`);
});
await check('warning for names Windows cannot open', async () => {
  await click(cell('song.mp3'));
  await key('F2');
  await until(`document.activeElement.className === 'rename'`);
  await js(`document.activeElement.select()`);
  await type('a:b.mp3');
  await key('Enter');
  await until(labelled('.note', 'ویندوز') + ' != null');
  await click(`document.querySelector('.note button')`);
  await until(() => has('song.mp3'), 'undone from the note');
  await until(`!!${cell('song.mp3')}`);
});
await check('a reload while typing a name does not close the field', async () => {
  await click(cell('song.mp3'));
  await key('F5');
  await key('F2');
  await until(`document.activeElement.className === 'rename'`);
  await sleep(700);
  same(await js(`document.activeElement.className`), 'rename');
  await key('Escape');
});
await check('changing the keyboard layout does not end a rename; clicking elsewhere does', async () => {
  await click(cell('song.mp3'));
  await key('F2');
  await until(`document.activeElement.className === 'rename'`);
  await type('one');
  // What a window hears when the system shows its list of layouts for a moment.
  await js(`(() => { const f = document.activeElement; f.dispatchEvent(new FocusEvent('blur')); window.dispatchEvent(new Event('blur')); window.dispatchEvent(new Event('focus')); f.dispatchEvent(new FocusEvent('focus')); })()`);
  await sleep(300);
  same(await js(`[document.activeElement.className, document.activeElement.value]`), ['rename', 'one.mp3']);
  expect(has('song.mp3'), 'renamed too early');
  await type('دو');
  await click(`document.querySelector('#status')`);
  await until(() => has('oneدو.mp3'), 'renamed by clicking elsewhere');
  await key('Ctrl+Z');
  await until(() => has('song.mp3'), 'undone');
  await until(`!!${cell('song.mp3')}`);
});
await check('new files: an empty one, one from a template', async () => {
  await goHome();
  await click(cell('inbox'), { count: 2 });
  await inFolder('inbox');
  const empty = async () => { await click(`document.querySelector('#content .scroll')`, { button: 'right' }); await click(labelled('.menu button', 'فایل تازه')); };
  await empty();
  await shot('40-new-file');
  await click(labelled('.menu button', 'فایل متنی'));
  await until(`document.activeElement.className === 'rename'`, 'the name field');
  await type('یادداشت');
  await key('Enter');
  await until(() => has('inbox/یادداشت.txt'), 'made and named');
  await empty();
  await click(labelled('.menu button', 'نامه.txt'));
  await until(`document.activeElement.className === 'rename'`, 'the name field');
  await key('Enter');
  await until(() => has('inbox/نامه.txt'), 'made');
  same(fs.readFileSync(at('inbox/نامه.txt'), 'utf8'), 'با سلام');
  for (const name of ['یادداشت.txt', 'نامه.txt']) fs.unlinkSync(at('inbox', name));
  await goHome();
});
await check('sorting from the toolbar, in icons', async () => {
  const names = () => js(`[...document.querySelectorAll('.cell')].sort((a, b) => a.dataset.i - b.dataset.i).map(c => c.querySelector('.name').textContent).filter(n => /\\.(zip|jpg|rs)$/.test(n))`);
  const sort = async text => { await click(`document.querySelector('[data-icon=order]')`); await click(labelled('.menu button', text)); };
  await sort('اندازه');
  same(await names(), ['photo.jpg', 'archive.zip', 'main.rs']);
  await sort('برعکس');
  same(await names(), ['main.rs', 'archive.zip', 'photo.jpg']);
  await click(`document.querySelector('[data-icon=order]')`);
  await shot('41-sort');
  await click(labelled('.menu button', 'نام'));
  same(await names(), ['archive.zip', 'main.rs', 'photo.jpg']);
});
await check('covers of films and PDFs, once they are turned on', async () => {
  await click(cell('films'), { count: 2 });
  await inFolder('films');
  await sleep(300);
  same(await js(`document.querySelectorAll('.cell img').length`), 0);
  await options('پیش‌نمایش فیلم');
  await until(`[...document.querySelectorAll('.cell img')].filter(i => i.complete && i.naturalWidth).length === 2`, 'two covers', 20000);
  await until(`document.querySelectorAll('.cell img').length === 2`, 'the icon of the broken film', 20000);
  await shot('42-covers');
  await click(cell('red.mp4'));
  await key(' ');
  await until(`document.querySelector('.look img')?.naturalWidth === 320`, 'a larger one', 15000);
  await key('Escape');
  await options('پیش‌نمایش فیلم');
  await until(`document.querySelectorAll('.cell img').length === 0`);
  await goHome();
});
await check('default file manager: on, a call from a browser, off', async () => {
  await options('فایل‌منیجر پیش‌فرض');
  await until(labelled('.note', 'فایل‌منیجر پیش‌فرض شد') + ' != null', 'on', 9000);
  expect(fs.readFileSync(at('.config/mimeapps.list'), 'utf8').includes('inode/directory=pro-file-default.desktop'), 'folders');
  expect(fs.readFileSync(path.join(work, 'data/dbus-1/services/org.freedesktop.FileManager1.service'), 'utf8').includes('/examples/bridge'), 'the service');
  await options('فایل‌منیجر پیش‌فرض');
  await until(labelled('.note', 'پیش‌فرض قبلی') + ' != null', 'off', 9000);
  expect(!fs.existsSync(path.join(work, 'data/dbus-1/services/org.freedesktop.FileManager1.service')), 'the service stayed');
});
await check('copy and paste, also with a Persian keyboard', async () => {
  await click(cell('archive.zip'));
  await key('Ctrl+C', 'ز');
  await click(cell('inbox'), { count: 2 });
  await inFolder('inbox');
  await key('Ctrl+V', 'ر');
  await until(() => has('inbox/archive.zip'), 'copied');
  expect(has('archive.zip'), 'the original is gone');
  await until(`!!${cell('archive.zip')}`);
});
await check('conflict: keep both, skip, replace with undo', async () => {
  await goHome();
  await click(cell('Documents'), { count: 2 });
  await inFolder('Documents');
  const paste = async button => {
    await click(cell('a.txt'));
    await key('Ctrl+C');
    await click(`document.querySelector('#places .place')`);
    await inFolder('home');
    await click(cell('inbox'), { count: 2 });
    await inFolder('inbox');
    await key('Ctrl+V');
    await until(`!!document.querySelector('.dialog')`, 'question');
    await shot('04-conflict');
    await click(labelled('.dialog .btn', button));
    await quiet();
    await sleep(150);
  };
  const back = async () => { await goHome(); await click(cell('Documents'), { count: 2 }); await inFolder('Documents'); };
  await paste('هر دو');
  await until(() => fs.readdirSync(at('inbox')).filter(n => n.startsWith('a')).length === 3, 'both');
  expect(fs.readFileSync(at('inbox/a.txt'), 'utf8') === 'old a', 'the old one changed');
  await back(); await paste('رد شود');
  expect(fs.readFileSync(at('inbox/a.txt'), 'utf8') === 'old a', 'skip replaced it');
  await back(); await paste('جایگزین');
  await until(() => fs.readFileSync(at('inbox/a.txt'), 'utf8') === 'new a', 'replaced');
  await key('Ctrl+Z');
  await until(() => has('inbox/a.txt') && fs.readFileSync(at('inbox/a.txt'), 'utf8') === 'old a', 'old one is back');
  await quiet();
  await goHome();
});
await check('drag moves, Ctrl+drag copies', async () => {
  await drag(cell('movie.mp4'), cell('Videos'), { drop: false });
  expect(await js(`!!document.querySelector('#ghost') && !!document.querySelector('.cell.drop')`), 'no feedback while dragging');
  await shot('05-drag');
  await mouse('mouseReleased', await spot(cell('Videos')));
  await until(() => has('Videos/movie.mp4') && !has('movie.mp4'), 'moved');
  await until(`!${cell('movie.mp4')}`);
  await drag(cell('song.mp3'), labelled('.place', 'موسیقی'), { mods: CTRL });
  await until(() => has('Music/song.mp3'), 'copied');
  expect(has('song.mp3'), 'the original is gone');
  await quiet();
});
const BRIDGE = 'window.__PRO_FILE_BRIDGE__';
const dragIn = (type, [x, y], paths) => js(`${BRIDGE}.dragIn(${JSON.stringify({ type, paths, x, y })})`);
await check('copy and paste between programs', async () => {
  fs.mkdirSync(at('outside'));
  for (const name of ['from outside.txt', 'cut outside.txt', 'dropped.txt', 'dropped in.txt']) fs.writeFileSync(at(`outside/${name}`), name);
  await goHome();
  await until(`!!${cell('outside')}`); // It moves the others along.
  await click(cell('song.mp3'));
  await key('Ctrl+C');
  same(await js(`JSON.stringify(${BRIDGE}.clipboard.held)`), JSON.stringify({ paths: [at('song.mp3')], cut: false }));
  await click(cell('Videos'), { count: 2 });
  await inFolder('Videos');
  const offer = (name, cut) => js(`${BRIDGE}.clipboard.held = ${JSON.stringify({ paths: [at(`outside/${name}`)], cut })}, 1`);
  await offer('from outside.txt', false);
  await key('Ctrl+V');
  await until(() => has('Videos/from outside.txt'), 'pasted');
  expect(has('outside/from outside.txt'), 'the original is gone');
  await quiet();
  await offer('cut outside.txt', true);
  await key('Ctrl+V');
  await until(() => has('Videos/cut outside.txt') && !has('outside/cut outside.txt'), 'moved');
  same(await js(`${BRIDGE}.clipboard.held.paths.length`), 0);
  await quiet();
  await goHome();
});
await check('drag out of the window and back, and in from other programs', async () => {
  await drag(cell('song.mp3'), [-20, 300]);
  same(await js(`JSON.stringify(${BRIDGE}.out)`), JSON.stringify([at('song.mp3')]));
  expect(!await js(`!!document.querySelector('#ghost, .drop')`), 'traces of the drag');
  // Back into our own window: moves, as if it had never left.
  const inbox = await spot(cell('inbox'));
  await dragIn('enter', inbox, [at('song.mp3')]);
  await dragIn('over', inbox);
  expect(await js(`!!document.querySelector('.cell.drop')`), 'no mark on the folder');
  await dragIn('drop', inbox, [at('song.mp3')]);
  await js(`${BRIDGE}.endDrag(), 1`);
  await until(() => has('inbox/song.mp3') && !has('song.mp3'), 'moved');
  await quiet();
  await until(`!${cell('song.mp3')}`);
  await key('Ctrl+Z');
  await until(() => has('song.mp3'), 'undone');
  await until(`!!${cell('song.mp3')}`);
  await sleep(600);
  // From another program: onto a folder, then onto the empty space. Always a copy.
  await dragIn('drop', await spot(cell('inbox')), [at('outside/dropped.txt')]);
  await until(() => has('inbox/dropped.txt'), 'dropped on a folder');
  await quiet();
  const empty = await js(`(() => { const r = document.querySelector('#content').getBoundingClientRect(); return [r.x + r.width / 2, r.bottom - 12]; })()`);
  await dragIn('drop', empty, [at('outside/dropped in.txt')]);
  await until(() => has('dropped in.txt'), 'dropped on the empty space');
  expect(has('outside/dropped.txt') && has('outside/dropped in.txt'), 'the originals are gone');
  await quiet();
  // The trash is only for our own files, and a web address is not a file.
  await dragIn('drop', await spot(`document.querySelector('[data-trash]')`), [at('outside/dropped.txt')]);
  await dragIn('drop', empty, ['https://example.org/x']);
  await sleep(300);
  expect(has('outside/dropped.txt'), 'a foreign file went to the trash');
  expect(!await js(`!!document.querySelector('.dialog')`), 'an error for a web address');
  // What the next checks expect.
  for (const name of ['outside', 'dropped in.txt', 'inbox/dropped.txt', 'Videos/from outside.txt', 'Videos/cut outside.txt']) fs.rmSync(at(name), { recursive: true });
  await until(`!${cell('outside')} && !${cell('dropped in.txt')}`);
});
await check('Escape cancels a drag; holding opens the folder', async () => {
  await drag(cell('song.mp3'), cell('Videos'), { drop: false });
  await key('Escape');
  await mouse('mouseReleased', await spot(cell('Videos')));
  await sleep(200);
  expect(has('song.mp3') && !has('Videos/song.mp3'), 'it moved anyway');
  await drag(cell('song.mp3'), cell('Videos'), { hold: 1300, drop: false });
  await inFolder('Videos');
  await key('Escape');
  await mouse('mouseReleased', [400, 400]);
  await goHome();
});
await check('trash, undo, put back, delete for good', async () => {
  await click(cell('song.mp3'));
  await key('Delete');
  await until(() => !has('song.mp3'), 'gone');
  await click(labelled('.note button', 'برگرداندن'));
  await until(() => has('song.mp3'), 'back');
  await until(`!!${cell('song.mp3')}`);
  await click(cell('song.mp3'));
  await key('Delete');
  await until(() => !has('song.mp3'), 'gone again');
  await click(labelled('.place', 'سطل'));
  await until(`!!${cell('song.mp3')}`);
  await shot('06-trash');
  await click(cell('song.mp3'), { count: 2 });
  await until(() => has('song.mp3'), 'put back');
  await goHome();
  await click(cell('song.mp3'));
  await key('Shift+Delete');
  await until(`!!document.querySelector('.dialog')`);
  await key('Escape');
  await quiet();
  expect(has('song.mp3'), 'deleted without an answer');
  await key('Shift+Delete');
  await click(`document.querySelector('.dialog .danger')`);
  await until(() => !has('song.mp3'), 'deleted');
  await until(`!${cell('song.mp3')}`);
  await quiet();
});
await check('Quick Look: text, picture, folder facts', async () => {
  await click(cell('گزارش ماهانه.txt'));
  await key(' ');
  await until(`document.querySelector('.look pre')?.textContent.includes('این یک گزارش')`, 'text');
  await shot('07-look-text');
  await js(`getSelection().selectAllChildren(document.querySelector('.look pre')); addEventListener('keydown', e => { window.free = !e.defaultPrevented; }, { once: true })`);
  await key('Ctrl+C');
  expect(await js('window.free'), 'Ctrl+C took the file, not the marked text');
  await key(' ');
  await quiet();
  await click(cell('photo.jpg'));
  await key(' ');
  await until(`document.querySelector('.look img')?.naturalWidth > 0`, 'picture');
  await shot('08-look-picture');
  await key('Escape');
  await click(cell('Pictures'));
  await key(' ');
  await until(labelled('.look dd', '۴ فایل') + ' != null');
  await shot('09-look-folder');
  await key('Escape');
  await quiet();
});
await check('search finds inside folders, skips node_modules', async () => {
  await key('Ctrl+F');
  await type('LIB');
  await until(labelled('#status', '۱ نتیجه') + ` != null && !!${cell('lib.rs')}`, 'one result');
  expect(await js(`document.activeElement.id`) === 'search', 'the search box lost the keyboard');
  await shot('10-search');
  await key('Escape');
  await until(`!!${cell('main.rs')}`);
});
await check('list view, sorting, hidden files', async () => {
  await key('Ctrl+2');
  await until(`!!document.querySelector('.head-row')`);
  const names = () => js(`[...document.querySelectorAll('.cell')].sort((a, b) => a.dataset.i - b.dataset.i).map(c => c.querySelector('.name').textContent)`);
  await click(`document.querySelector('.head-row .c-size')`);
  const files = (await names()).filter(n => n.includes('.'));
  same(files[0], 'photo.jpg');
  await shot('11-list');
  await key('Ctrl+H');
  await until(`!!${cell('.hidden-file')}`);
  await key('Ctrl+H');
  await click(`document.querySelector('.head-row .c-name')`);
});
await check('column view', async () => {
  await key('Ctrl+3');
  await until(`document.querySelectorAll('.columns .pane').length === 2`, 'two columns');
  await click(cell('پروژه‌ها'));
  await inFolder('پروژه‌ها');
  await click(cell('pro-file'));
  await inFolder('pro-file');
  await until(`document.querySelectorAll('.columns .pane').length === 4`, 'four columns');
  await shot('12-columns');
  await key('ArrowRight');
  await inFolder('پروژه‌ها');
  await key('Ctrl+1');
  await until(`!!document.querySelector('.tile')`);
  await goHome();
});
await check('50,000 files: opens fast, few elements, End works', async () => {
  // The better of two, since other programs may keep the computer busy.
  let took = Infinity;
  for (let i = 0; i < 2 && took >= 3000; i++) {
    await goHome();
    const from = Date.now();
    await click(cell('many'), { count: 2 });
    await inFolder('many');
    await until(`!!${cell('فایل 1.txt')}`);
    took = Math.min(took, Date.now() - from);
  }
  expect(await js(`document.querySelectorAll('.cell').length`) < 200, 'too many elements');
  await key('End');
  await until(`!!${cell('فایل 50000.txt')}`);
  same(await chosen(), ['فایل 50000.txt']);
  await key('Ctrl+A');
  await until(labelled('#status', '۵۰٬۰۰۰ مورد از ۵۰٬۰۰۰') + ' != null');
  console.log(`      50,000 files on screen in ${took} ms`);
  expect(took < 3000, `took ${took} ms`);
  await goHome();
});
await check('changes made by other programs appear', async () => {
  write('from-outside.txt');
  await until(`!!${cell('from-outside.txt')}`);
  fs.unlinkSync(at('from-outside.txt'));
  await until(`!${cell('from-outside.txt')}`);
});
await check('a double click survives a redraw between the clicks', async () => {
  await goHome();
  const p = await spot(cell('Documents'));
  await click(p);
  await js(`for (let i = 0; i < 2; i++) document.body.dispatchEvent(new KeyboardEvent('keydown', { code: 'KeyH', key: 'h', ctrlKey: true, bubbles: true }))`);
  await click(p, { count: 1 });
  await inFolder('Documents');
  // Two clicks on different things are not a double click.
  await goHome();
  await click(cell('Documents'));
  await click(cell('Music'));
  await sleep(200);
  same(await title(), 'home');
  same(await chosen(), ['Music']);
});
await check('a click survives a redraw between press and release', async () => {
  const p = await spot(`document.querySelectorAll('.place')[2]`);
  await mouse('mousePressed', p, { clickCount: 1 });
  write('meanwhile.txt');
  await sleep(500);
  await mouse('mouseReleased', p, { clickCount: 1 });
  await inFolder('Documents');
  await goHome();
});
await check('tabs', async () => {
  await key('Ctrl+T');
  await until(`document.querySelectorAll('.tab').length === 2`);
  await click(cell('Pictures'), { count: 2 });
  await inFolder('Pictures');
  await until(`document.querySelectorAll('.cell img').length === 4 && [...document.querySelectorAll('.cell img')].every(i => i.naturalWidth)`, 'four thumbnails');
  await shot('13-tabs');
  await click(`document.querySelectorAll('.tab')[0]`);
  await inFolder('home');
  await key('Ctrl+Tab');
  await inFolder('Pictures');
  await key('Ctrl+W');
  await until(`document.querySelectorAll('.tab').length === 1`);
  await inFolder('home');
});
await check('menus stay inside the window', async () => {
  await click(cell('main.rs'), { button: 'right' });
  await until(`!!document.querySelector('.menu')`);
  await shot('14-menu');
  const fits = `(() => { const r = document.querySelector('.menu').getBoundingClientRect(); return r.x >= 0 && r.y >= 0 && r.right <= innerWidth && r.bottom <= innerHeight; })()`;
  expect(await js(fits), 'cut off');
  await key('Escape');
  await click([20, 690], { button: 'right' });
  await quiet();
});
await check('typed address, wrong address', async () => {
  await key('Ctrl+L');
  await until(`document.activeElement.id === 'address'`);
  await type('~/Documents/');
  await key('Enter');
  await inFolder('Documents');
  await key('Ctrl+L');
  await type('/nowhere/at/all');
  await key('Enter');
  await until(`!!document.querySelector('.note')`, 'message');
  expect(await js(`document.activeElement.id`) === 'address', 'the field closed');
  await key('Escape');
  errors.length = 0; // This one was provoked.
  await goHome();
});
await check('a big copy shows progress, can pause and be cancelled', async () => {
  fs.mkdirSync(at('big'));
  execFileSync('dd', ['if=/dev/urandom', `of=${at('big/one.bin')}`, 'bs=1M', 'count=300', 'status=none']);
  for (let i = 2; i <= 4; i++) fs.linkSync(at('big/one.bin'), at(`big/${i}.bin`));
  await until(`!!${cell('big')}`);
  await drag(cell('big'), cell('inbox'), { mods: CTRL });
  await until(`!!document.querySelector('.job')`, 'job card');
  await click(`document.querySelector('.job button')`);
  const width = () => js(`document.querySelector('.job .line i')?.style.width`);
  // The piece being written may still finish.
  await until(async () => { const before = await width(); await sleep(600); return before && before === await width(); }, 'standing still');
  await shot('15-job');
  await click(`document.querySelectorAll('.job button')[1]`);
  await until(`!document.querySelector('.job')`, 'card is gone');
  await until(labelled('.note', 'لغو شد') + ' != null');
  const left = has('inbox/big') ? fs.readdirSync(at('inbox/big')).filter(n => n.includes('tmp') || fs.statSync(at('inbox/big', n)).size !== 300 << 20) : [];
  same(left, []);
});

/* The disk page gets made-up answers: a test must not check or repair real disks. */
const SICK = {
  drive: { id: 'x', device: '/dev/fake', model: 'ST250 <b>', bus: '', size: 250e9, spinning: true,
    smart: { failing: false, hours: 3127, temperature: 26, reallocated: 8, pending: 0, uncorrectable: 8, reported: 3, cable: 0, life: null },
    volumes: [
      { device: '/dev/fake1', label: 'BackUp', fs: 'ntfs', size: 1, free: 1, mounted: true, system: false, check: 'ntfsfix -n /dev/fake1', repair: 'ntfsfix -d /dev/fake1', lock: 'rescue-first' },
      { device: '/dev/fake2', label: 'Good', fs: 'ext4', size: 1, free: 1, mounted: true, system: false, check: 'e2fsck -f -n /dev/fake2', repair: 'e2fsck -f -y /dev/fake2', lock: null }] },
  findings: [{ code: 'uncorrectable', level: 'bad', n: 8, device: null }, { code: 'reallocated', level: 'watch', n: 8, device: null }],
  verdict: 'bad', first: { time: 1798000000 }, log: null, strays: [{ name: '/media/me/Old', path: home }],
};
const openSick = () => js(`import('/js/health.js').then(m => { m.openHealth('/dev/fake1'); })`);
const asked = () => js('window.asked.map(a => a.join(" "))');
await check('disk page: the real one opens and only reads', async () => {
  await click(labelled('.place', 'دیسک سیستم'), { button: 'right' });
  await click(labelled('.menu button', 'سلامت دیسک'));
  await until(`!!document.querySelector('.verdict')`, 'the report', 15000);
  await shot('18-health-real');
  await key('Escape');
  await quiet();
});
await check('disk page: findings, locked repair, rescue', async () => {
  await js(`(() => { const b = window.__PRO_FILE_BRIDGE__; const real = window.realCall = b.call; window.asked = []; window.answers = { health: ${Q(SICK)}, health_check: false, health_repair: true, health_scan: 77, health_rescue: 78, unmount: null, mount: null, job: null };
    b.call = async (name, input) => { if (!(name in window.answers)) return real(name, input); if (name !== 'health') window.asked.push([name, input.device ?? '', input.command ?? input.action ?? input.to ?? '']); return structuredClone(window.answers[name]); }; })()`);
  await openSick();
  await until(labelled('.findings b', '۸ سکتور قابل اصلاح نیست') + ' != null');
  await shot('19-health-sick');
  const buttons = row => js(`[...document.querySelectorAll('.volume')[${row}].querySelectorAll('button')].map(b => b.textContent + (b.disabled ? '-' : ''))`);
  same(await buttons(0), ['نجات فایل‌ها', 'بررسی', 'تعمیر-']);
  same(await buttons(1), ['نجات فایل‌ها', 'بررسی', 'تعمیر']);
  await click(`document.querySelectorAll('.volume')[0].querySelector('button')`);
  await click(labelled('.dialog .btn', 'خانه'));
  await until(async () => Q(await asked()) === Q([`health_rescue /dev/fake1 ${home}`]), 'rescue was asked for');
  await quiet();
});
await check('disk page: checking unmounts first and mounts again', async () => {
  await js('window.asked = []');
  await openSick();
  await click(`document.querySelectorAll('.volume')[1].querySelectorAll('button')[1]`);
  await until(`document.querySelector('.dialog .code')?.textContent === 'e2fsck -f -n /dev/fake2'`, 'the command is shown');
  await click(`document.querySelector('.dialog .main')`);
  await until(labelled('.volume', 'خطا دارد') + ' != null');
  same(await asked(), ['unmount /dev/fake2 ', 'health_check /dev/fake2 ', 'mount /dev/fake2 ']);
});
await check('disk page: repair only after agreeing to the exact command', async () => {
  await js('window.asked = []');
  const press = () => click(`document.querySelectorAll('.volume')[1].querySelectorAll('button')[2]`);
  await press();
  await until(`document.querySelector('.dialog .code')?.textContent === 'e2fsck -f -y /dev/fake2'`, 'the command is shown');
  await shot('20-repair');
  await key('Enter'); // The safe answer has the keyboard.
  await until(`!!document.querySelector('.verdict')`);
  same(await asked(), []);
  await press();
  await click(`document.querySelector('.dialog .danger')`);
  await until(labelled('.note', 'تعمیر تمام شد') + ' != null');
  same(await asked(), ['unmount /dev/fake2 ', 'health_repair /dev/fake2 e2fsck -f -y /dev/fake2', 'mount /dev/fake2 ']);
});
await check('disk page: scan map, pause, result', async () => {
  await js('window.asked = []');
  await click(labelled('.surface button', 'اسکن سریع'));
  await until(labelled('.surface p', 'منتظر') + ' != null');
  const send = event => js(`import('/js/health.js').then(m => { m.scanEvent(${Q({ type: 'scan', id: 77, device: '/dev/fake1', slow: 1, speed: 1e8, total: 4e8, ...event })}); })`);
  await send({ state: 'running', read: 1e8, bad: 0, map: 'g'.repeat(99) + 's' + '.'.repeat(300) });
  same(await js(`['g', 's', 'b'].map(c => document.querySelectorAll('.squares .' + c).length)`), [99, 1, 0]);
  await click(labelled('.surface button', 'توقف'));
  await until(labelled('.surface button', 'ادامه') + ' != null');
  await click(labelled('.surface button', 'ادامه'));
  await send({ state: 'done', read: 4e8, bad: 8192, map: 'g'.repeat(399) + 'b', files: ['/media/x/<i>photo.jpg'], unknown: false });
  await until(labelled('.paths li', '<i>photo.jpg') + ' != null');
  await js(`document.querySelector('.health').scrollTop = 9999`);
  await shot('21-scan');
  same(await asked(), ['health_scan /dev/fake1 ', 'job  pause', 'job  resume']);
  await key('Escape');
  await quiet();
  await js('window.__PRO_FILE_BRIDGE__.call = window.realCall');
});

/* Backups, for real, in the made-up home folder. */
const set = (selector, text) => js(`(() => { const n = document.querySelector(${Q(selector)}); n.value = ${Q(text)}; n.dispatchEvent(new Event('input', { bubbles: true })); })()`);
const inPage = text => until(labelled('.backup', text) + ' != null', text);
const backupPage = async () => { await click(`document.querySelector('[data-icon=gear]')`); await click(labelled('.menu button', 'بکاپ با قوانین')); };
await check('backup: from a folder to a seen and agreed plan', async () => {
  write('پروژه‌ها/pro-file/.gitignore', 'dist/\n.env\n');
  write('پروژه‌ها/pro-file/.env', 'KEY');
  write('پروژه‌ها/pro-file/dist/out.js', 'out');
  await goHome();
  await click(cell('پروژه‌ها'), { button: 'right' });
  await click(labelled('.menu button', 'بکاپ این پوشه'));
  await until(`document.querySelectorAll('.entry input').length === 3`);
  same(await js(`document.querySelectorAll('.entry input')[1].value`), 'پروژه‌ها');
  await set('.entry.browse:nth-of-type(2) input', at('پروژه‌ها/inside'));
  await shot('22-backup-new');
  await click(labelled('.backup .btn', 'ساختن و دیدن'));
  await until(labelled('.problem', 'داخل هم') + ' != null', 'overlap is refused');
  await set('.entry.browse:nth-of-type(2) input', at('Backup/projects'));
  await click(labelled('.backup .btn', 'ساختن و دیدن'));
  await inPage('فایل کپی می‌شود');
  same(fs.readdirSync(at('Backup/projects')), ['.backup-state']);
  await js(`document.querySelectorAll('.backup details').forEach(d => { d.open = true; })`);
  const text = await js(`document.querySelector('.backup').textContent.replace(/[\u2066-\u2069]/g, '')`);
  for (const part of ['دوباره ساخته می‌شود (node)', '«dist/» در .gitignore', 'روی یک دیسک‌اند']) expect(text.includes(part), `${part} is not in: ${text}`);
  await shot('23-backup-plan');
  await click(labelled('.backup .btn', 'شروع کپی'));
  await until(() => has('Backup/projects/pro-file/.env'), 'the copy');
  // The last flush waits for all the files this test made.
  await until(labelled('.note', 'بکاپ تمام شد') + ' != null', 'the end', 40000);
  expect(!has('Backup/projects/pro-file/node_modules') && !has('Backup/projects/pro-file/dist'), 'copied too much');
});
await check('backup: list, up to date, verify, restore', async () => {
  await quiet();
  await backupPage();
  await inPage('آخرین بکاپ کامل');
  await shot('24-backup-list');
  await click(labelled('.backup .btn', 'دیدن تغییرات'));
  await inPage('بکاپ به‌روز است');
  expect(!(await js(`!!${labelled('.backup .btn', 'شروع کپی')}`)), 'nothing to start');
  await click(labelled('.backup .btn', 'عقب'));
  await click(labelled('.backup .link', 'بررسی سالم بودن'));
  await until(labelled('.note', 'بکاپ سالم است') + ' != null');
  await backupPage();
  await click(labelled('.backup .link', 'برگرداندن فایل‌ها'));
  await click(labelled('.dialog .btn', 'خانه'));
  await click(labelled('.dialog .btn', 'نشان بده'));
  await inFolder('پروژه‌ها - restored');
  same(fs.readFileSync(at('پروژه‌ها - restored/pro-file/.env'), 'utf8'), 'KEY');
  await goHome();
});
await check('backup: asks about unique files, follows a moved folder, shows install commands', async () => {
  write('پروژه‌ها/pro-file/.gitignore', 'dist/\n.env\n*.db\n');
  write('پروژه‌ها/pro-file/local.db', 'only here');
  write('پروژه‌ها/pro-file/old.db', 'junk');
  fs.renameSync(at('پروژه‌ها/pro-file/src'), at('پروژه‌ها/pro-file/source'));
  await quiet();
  await backupPage();
  await click(labelled('.backup .btn', 'دیدن تغییرات'));
  await inPage('ثبت جواب');
  same(await js(`[...document.querySelectorAll('.questions .choice')].map(n => n.textContent)`), ['pro-file/local.db', 'pro-file/old.db']);
  expect(!(await js(`!!${labelled('.backup .btn', 'شروع کپی')}`)), 'starts without an answer');
  await inPage('۱ فایل فقط جابه‌جا شده');
  await shot('26-backup-asks');
  await click(`document.querySelectorAll('.questions input')[1]`);
  await click(labelled('.backup .btn', 'ثبت جواب'));
  await click(labelled('.backup .btn', 'شروع کپی'));
  await until(labelled('.note', 'بکاپ تمام شد') + ' != null', 'the end', 40000);
  expect(has('Backup/projects/pro-file/local.db') && !has('Backup/projects/pro-file/old.db'), 'the answers count');
  expect(has('Backup/projects/pro-file/source/lib.rs') && !has('Backup/projects/pro-file/src'), 'moved along');
  await quiet();
  await backupPage();
  await click(labelled('.backup .link', 'برگرداندن فایل‌ها'));
  await click(labelled('.dialog .btn', 'خانه'));
  await until(labelled('.dialog li', "cd 'pro-file' && npm install") + ' != null', 'the commands');
  await shot('26-backup-commands');
  await key('Escape');
  await quiet();
});
await check('backup: secrets are encrypted, and only the password brings them back', async () => {
  await quiet();
  await backupPage();
  await click(labelled('.backup .link', 'رمزگذاری'));
  const passwords = `document.querySelectorAll('.backup input[type=password]')`;
  await until(`${passwords}.length === 2`);
  const fillIn = (i, text) => js(`${passwords}[${i}].value = ${Q(text)}`);
  await fillIn(0, 'a long password');
  await fillIn(1, 'a long passwort');
  await click(labelled('.backup .btn', 'رمزگذاری و دیدن'));
  await inPage('دو رمز یکی نیستند');
  await fillIn(1, 'a long password');
  await shot('27-backup-encrypt');
  await click(labelled('.backup .btn', 'رمزگذاری و دیدن'));
  await until(labelled('.backup .btn', 'شروع کپی') + ' != null', 'the plan', 30000);
  await click(labelled('.backup .btn', 'شروع کپی'));
  await until(() => !fs.readFileSync(at('Backup/projects/pro-file/.env')).includes('KEY'), 'encrypted', 40000);
  await until(labelled('.note', 'بکاپ تمام شد') + ' != null', 'the end', 40000);
  await quiet();
  await backupPage();
  await click(labelled('.backup .link', 'برگرداندن فایل‌ها'));
  await click(labelled('.dialog .btn', 'خانه'));
  await until(`${passwords}.length === 1`, 'asks for the password');
  await fillIn(0, 'not this one');
  await click(labelled('.backup .btn', 'برگرداندن فایل‌ها'));
  await until(labelled('.backup .problem', 'رمز درست نیست') + ' != null', 'refused', 30000);
  await fillIn(0, 'a long password');
  await click(labelled('.backup .btn', 'برگرداندن فایل‌ها'));
  await click(labelled('.dialog .btn', 'نشان بده'));
  await until(`document.querySelector('#crumbs').textContent.includes('restored')`);
  const folder = fs.readdirSync(home).filter(n => n.includes('restored')).map(n => at(n, 'pro-file/.env')).map(f => fs.readFileSync(f, 'utf8'));
  expect(folder.every(text => text === 'KEY'), `restored: ${folder}`);
  await goHome();
});
await check('backup: own rules file, mistakes, rule tester, draft survives', async () => {
  const rules = fs.readFileSync(at('.config/pro-file/backups/پروژه-ها.toml'), 'utf8').replace(/^name = .*$/m, 'name = "mine"').replace(/^path = .*$/m, `path = ${Q(at('Backup/mine'))}`);
  const file = path.join(work, 'mine.toml');
  fs.writeFileSync(file, rules.replace('gitignore ', 'gitingore '));
  await backupPage();
  await inPage('بکاپ تازه');
  const { root } = await cdp('DOM.getDocument', { depth: 1 });
  const { nodeId } = await cdp('DOM.querySelector', { nodeId: root.nodeId, selector: '.backup input[type=file]' });
  await cdp('DOM.setFileInputFiles', { nodeId, files: [file] });
  await until(`!!document.querySelector('.backup textarea')`, 'the rules');
  await click(labelled('.backup .btn', 'ذخیره'));
  await until(labelled('.problem pre', 'gitingore') + ' != null', 'the mistake is named');
  await set('.backup textarea', rules);
  await set('.backup input[type=text]', 'pro-file/dist/out.js');
  await until(labelled('.decision.bad', '«dist/» در .gitignore') + ' != null');
  await set('.backup input[type=text]', 'pro-file/.env');
  await until(labelled('.decision.good', 'always_keep') + ' != null');
  await shot('25-backup-rules');
  await key('Escape');
  await quiet();
  await backupPage();
  await until(`document.querySelector('.backup textarea')?.value.includes('"mine"')`, 'the unsaved text');
  await click(labelled('.backup .btn', 'ذخیره'));
  await until(`document.querySelectorAll('.saved').length === 2`, 'two backups');
  await click(`[...document.querySelectorAll('.saved')].find(n => n.textContent.includes('mine')).querySelector('.link:last-child')`);
  await click(labelled('.dialog .btn', 'حذف از فهرست'));
  await until(`document.querySelectorAll('.saved').length === 1`, 'one backup');
  await key('Escape');
  await quiet();
});
/* Tools. */
await check('backup: a new one step by step, places chosen in a window', async () => {
  fs.mkdirSync(at('Backup'), { recursive: true });
  write('site/index.html', '<p>');
  write('site/debug.log', 'log');
  write('site/raw/a.raw', 'raw');
  write('site/.venv/pyvenv.cfg', 'home = x');
  await quiet();
  await goHome();
  await backupPage();
  await click(labelled('.backup .btn', 'بکاپ تازه'));
  const browse = n => click(`document.querySelectorAll('.entry.browse .btn')[${n}]`);
  // The exact name: a real disk may be on screen a moment before, with names like it.
  const opened = name => until(`document.querySelector('.c-crumbs button:last-child')?.textContent === ${Q(name)}`, name);
  const walk = async name => { await click(`[...document.querySelectorAll('.c-list button')].find(n => n.querySelector('span').textContent === ${Q(name)})`); await opened(name); };
  await browse(0);
  await walk('site');
  await click(labelled('.chooser .btn', 'انتخاب «site»'));
  await until(`document.querySelectorAll('.entry input')[1].value === 'site'`, 'the name follows');
  await browse(1);
  await click(labelled('.c-places button', 'خانه'));
  await opened('home');
  await walk('Backup');
  await click(labelled('.chooser .btn', 'پوشهٔ تازه'));
  await js(`document.querySelector('.c-new input').value = 'here'`);
  await click(`document.querySelector('.c-new .btn')`);
  await until(labelled('.c-crumbs button:last-child', 'here') + ' != null', 'made and opened');
  await shot('43-chooser');
  await click(labelled('.chooser .btn', 'انتخاب «here»'));
  await until(`document.querySelectorAll('.entry input')[2].value === ${Q(at('Backup/here/site'))}`, 'the backup gets a folder of its own');
  await click(labelled('.backup .btn', 'انتخاب چیزهایی'));
  await until(`document.querySelectorAll('.steps button').length === 5`, 'the steps');
  await until(labelled('.guide', 'هر چه اینجا') + ' != null', 'the guide');
  const box = text => `${labelled('.tick', text)}?.querySelector('input')`;
  same(await js(`[${box('محیط پایتون')}.checked, ${box('گزارش برنامه‌ها')}.checked]`), [true, false]);
  await click(box('گزارش برنامه‌ها'));
  await click(box('فایل‌های موقت'));
  await click(box('فایل‌های موقت'));
  await set('.adder[data-list=not_needed] input', 'cache/');
  await click(`document.querySelector('.adder[data-list=not_needed] .btn')`);
  await until(labelled('.chip', '**/cache/**') + ' != null', 'the pattern is completed');
  await click(`document.querySelectorAll('.adder[data-list=not_needed] .btn')[1]`);
  await walk('raw');
  await click(labelled('.chooser .btn', 'انتخاب «raw»'));
  await until(labelled('.chip', '/raw/**') + ' != null', 'a folder from the files');
  await js(`document.querySelector('.backup').scrollTop = 0`);
  await shot('44-rules-what');
  await js(`document.querySelector('.lesson').open = true; document.querySelector('.lesson').scrollIntoView()`);
  await shot('45-rules-lesson');
  await click(labelled('.backup .btn', 'مرحلهٔ بعد'));
  await until(`document.querySelectorAll('.group:not(.rest)').length === 2`);
  await shot('46-rules-compare');
  await click(labelled('.backup .btn', 'مرحلهٔ بعد'));
  await until(labelled('.setting', 'فایلی که پاک') + ' != null');
  await shot('47-rules-old');
  await click(labelled('.steps button', 'امتحان'));
  await set('.adder input', 'debug.log');
  await until(labelled('.decision.bad', '*.log') + ' != null', 'the verdict');
  await click(labelled('.backup .link', 'متن قوانین'));
  const text = await until(`document.querySelector('.backup textarea')?.value`);
  expect(/not_needed +=.*"\*\.log", "\*\*\/cache\/\*\*", "\/raw\/\*\*"/.test(text), text);
  expect(text.includes('# kept even when') && !text.includes('*.tmp'), text);
  await click(labelled('.backup .link', 'مرحله‌به‌مرحله'));
  await until(`!!document.querySelector('.steps')`);
  await click(labelled('.backup .btn', 'ساختن و دیدن'));
  await inPage('فایل کپی می‌شود');
  await click(labelled('.backup .btn', 'شروع کپی'));
  await until(labelled('.note', 'بکاپ تمام شد') + ' != null', 'the end', 40000);
  same(fs.readdirSync(at('Backup/here/site')).sort(), ['.backup-state', 'index.html']);
  await key('Escape');
  await quiet();
});
await check('backup list: made by hand, runs when the disk comes, shows each folder', async () => {
  write('notes/n.txt', 'n');
  await js(`(() => { const b = window.__PRO_FILE_BRIDGE__; const real = window.realCall = b.call; window.plugged = true;
    b.call = async (name, input) => { const answer = await real(name, input);
      if (name !== 'disks') return answer;
      const mine = answer.filter(d => d.id && d.path && ${Q(home)}.startsWith(d.path)).sort((a, b) => b.path.length - a.path.length)[0];
      // The other disks of this computer are never offered here.
      return window.plugged ? [{ ...mine, system: false }] : []; }; })()`);
  await until(labelled('.place', 'دیسک سیستم') + ` != null && document.querySelectorAll('.place.disk').length === 1`, 'the disk', 9000);
  await backupPage();
  await click(labelled('.backup .btn', 'فهرست تازه'));
  await until(`!!document.querySelector('.cards')`);
  await shot('48-list-new');
  await set('.backup input[type=text]', 'هارد کار');
  for (const name of ['notes', 'site']) {
    await click(labelled('.backup .btn', 'اضافه کردن پوشه'));
    await click(labelled('.c-places button', 'خانه')); await until(`document.querySelector('.c-crumbs button:last-child')?.textContent === 'home'`, 'home in the chooser');
    await click(labelled('.c-list button', name));
    await click(labelled('.chooser .btn', `انتخاب «${name}»`));
    await until(labelled('.folders li', name) + ' != null', name);
  }
  await until(labelled('.folders li', 'site') + '.textContent.length > 0');
  await set('.entry.browse input', at('Backup/list'));
  await click(labelled('.backup .btn', 'تنظیم قانون کلی'));
  await until(`document.querySelectorAll('.steps button').length === 3`);
  await click(labelled('.backup .btn', 'قبول'));
  await until(`document.querySelectorAll('.folders li').length === 2`);
  await shot('49-list-form');
  await js(`window.plugged = false`);
  await click(`[...document.querySelectorAll('.backup .acts .btn')].find(b => b.textContent === 'ذخیره')`);
  await until(labelled('.list', 'هارد کار') + ' != null', 'saved');
  await until(`!${labelled('.place', 'دیسک سیستم')}`, 'unplugged', 9000);
  expect(!has('Backup/list'), 'started too early');
  await js(`window.plugged = true`);
  await until(() => has('Backup/list/notes/n.txt'), 'started by itself', 20000);
  await until(labelled('.note', 'تمام شد') + ' != null', 'the end', 40000);
  // `site` has a backup of its own, so it goes where that says.
  expect(!has('Backup/list/site'), 'its own rules count');
  await until(`document.querySelectorAll('.results li').length === 2`, 'each folder');
  await js(`document.querySelector('.list details').open = true; document.querySelector('.list').scrollIntoView()`);
  await shot('50-list-done');
  await click(labelled('.results li', 'notes') + `?.querySelector('.link')`);
  await inPage('بکاپ به‌روز است');
  await click(labelled('.backup .btn', 'عقب'));
  await click(labelled('.list .link', 'حذف از فهرست'));
  await click(labelled('.dialog .btn', 'حذف از فهرست'));
  await until(`!document.querySelector('.list')`, 'forgotten');
  await js('window.__PRO_FILE_BRIDGE__.call = window.realCall');
  await key('Escape');
  await quiet();
});
await check('palette: a command, a folder below, the keyboard', async () => {
  await goHome();
  await key('Ctrl+K');
  await until(`document.activeElement.closest('.palette') != null`);
  await type('lib');
  await until(`document.querySelectorAll('.finds button').length === 0`, 'no command is called lib');
  await key('Escape');
  await quiet();
  await key('Ctrl+K');
  await type('node_mod');
  await until(labelled('.finds button', 'node_modules') + ' != null', 'a folder deep inside');
  await shot('26-palette');
  await key('Enter');
  await inFolder('node_modules');
  await key('Ctrl+K');
  await type('سطل');
  await until(`document.querySelector('.finds .on')?.textContent === 'سطل زباله'`);
  await key('Enter');
  await inFolder('سطل زباله');
  await goHome();
});
await check('space map: areas follow sizes, folders open', async () => {
  const ratio = await js(`import('/js/tools.js').then(m => { const b = m.layout([50, 30, 15, 5], 600, 360); return b.map(([x, y, w, h]) => [Math.round(w * h / 2160), x >= 0 && y >= 0 && x + w <= 600.01 && y + h <= 360.01]); })`);
  same(ratio, [[50, true], [30, true], [15, true], [5, true]]);
  await options('چه چیزی جا گرفته');
  await until(`document.querySelectorAll('.map button').length > 0`, 'the map of home', 15000);
  await key('Escape');
  await quiet();
  write('weights/films/a.mkv', 'x'.repeat(5e6));
  write('weights/photos/b.jpg', 'x'.repeat(3e6));
  write('weights/song.mp3', 'x'.repeat(1.5e6));
  write('weights/tiny.txt', 'x');
  await js(`import('/js/tools.js').then(m => { m.openSpace(${Q(at('weights'))}); })`);
  await until(`document.querySelectorAll('.map button').length === 3`, 'three boxes', 15000);
  expect(await js(`document.querySelector('.tools .aside')?.textContent.includes('۱ مورد کوچک')`), 'the small file is not mentioned');
  same(await js(`[...document.querySelectorAll('.map b')].map(b => b.textContent)`), ['films', 'photos', 'song.mp3']);
  expect(await js(`(() => { const m = document.querySelector('.map').getBoundingClientRect(); return [...document.querySelectorAll('.map button')].every(b => { const r = b.getBoundingClientRect(); return r.left >= m.left - 1 && r.right <= m.right + 1 && r.bottom <= m.bottom + 1; }); })()`), 'a box leaves the map');
  await shot('27-space');
  await click(`document.querySelector('.map button.folder')`);
  await until(`document.querySelector('.tools .sum p')?.textContent.endsWith('/weights/films') && !!document.querySelector('.map')`, 'inside', 15000);
  await key('Escape');
  await quiet();
});
await check('cleaning: old projects ticked, asks, only that folder goes', async () => {
  write('old/package.json', '{}');
  write('old/index.js', 'mine');
  write('old/node_modules/a.js', 'x'.repeat(3e6));
  write('new/package.json', '{}');
  write('new/node_modules/a.js', 'x'.repeat(2e6));
  const past = new Date(Date.now() - 90 * 24 * 3600e3);
  for (const n of ['old/package.json', 'old/index.js']) fs.utimesSync(at(n), past, past);
  await options('آزاد کردن فضا');
  await until(`document.querySelectorAll('.choice').length === 2`, 'two projects', 15000);
  same(await js(`[...document.querySelectorAll('.choice')].map(n => [n.querySelector('b').textContent, n.querySelector('input').checked])`), [['old', true], ['new', false]]);
  await shot('28-leftovers');
  await click(labelled('.tools .btn', 'پاک کردن'));
  await key('Enter'); // The safe answer has the keyboard.
  await until(`document.querySelectorAll('.choice').length === 2`, 'nothing happened', 15000);
  expect(has('old/node_modules'), 'deleted without agreement');
  await click(labelled('.tools .btn', 'پاک کردن'));
  await click(labelled('.dialog .btn', 'حذف کن'));
  await until(() => !has('old/node_modules'), 'cleaned');
  expect(has('old/index.js') && has('new/node_modules/a.js'), 'too much is gone');
  await until(`document.querySelectorAll('.choice').length === 1`, 'the new list', 15000);
  await key('Escape');
});
await check('duplicates: one always stays, the rest goes to the trash', async () => {
  for (const n of ['one', 'two', 'three']) write(`copies/${n}.bin`, 'same'.repeat(9000));
  await until(cell('copies') + ' != null');
  await js(`import('/js/tools.js').then(m => { m.openTwins(${Q(at('copies'))}); })`);
  await until(`document.querySelectorAll('.twins input').length === 3`, 'three copies');
  const box = i => `document.querySelectorAll('.twins input')[${i}]`;
  await click(box(0));
  await click(box(1));
  same(await js(`${box(2)}.disabled`), true);
  await shot('29-twins');
  await click(labelled('.tools .btn', 'به سطل زباله'));
  await until(() => fs.readdirSync(at('copies')).length === 1, 'two are gone');
  await until(labelled('.tools b', 'فایل تکراری پیدا نشد') + ' != null');
  await click(labelled('.note button', 'برگرداندن'));
  await until(() => fs.readdirSync(at('copies')).length === 3, 'undo');
  await key('Escape');
  await quiet();
});
await check('git: a dot on projects with unsaved work', async () => {
  const git = (...a) => execFileSync('git', ['-C', at('repos/mine'), '-c', 'user.name=t', '-c', 'user.email=t@t', ...a]);
  write('repos/mine/a.txt');
  git('init', '-q', '-b', 'main');
  await goHome();
  await until(`!!${cell('repos')}`);
  await sleep(300); // New folders may still move the others along.
  await click(cell('repos'), { count: 2 });
  await until(`document.querySelector('.badge.changed')?.title.includes('main')`, 'the dot');
  await shot('30-git');
  git('add', '.');
  git('commit', '-q', '-m', 'x');
  await key('F5');
  await until(`!!document.querySelector('.badge.ahead') && !document.querySelector('.badge.changed')`, 'committed, not pushed');
  await goHome();
});
await check('git: commit, push, history, branches, and the page stays while browsing', async () => {
  const repo = at('repos/mine');
  const git = (...a) => execFileSync('git', ['-C', repo, ...a], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] });
  execFileSync('git', ['init', '-q', '--bare', '-b', 'main', path.join(work, 'server.git')]);
  git('config', 'user.name', 'Sara');
  git('config', 'user.email', 'sara@example.com');
  git('remote', 'add', 'origin', path.join(work, 'server.git'));
  write('repos/mine/src/a b.js', 'one\ntwo\n');
  write('repos/mine/خانه.txt', 'x');
  await click(cell('repos'), { count: 2 });
  await click(cell('mine'), { count: 2 });
  await inFolder('mine');
  await click(labelled('.git-chip', 'ابزار گیت'));
  await inGit('هنوز پوش نشده');
  await inGit('a b.js');
  await until(labelled('.badge.letter', '+') + ' != null', 'a mark on the new file');
  await until(labelled('.git-chip', '۲ تغییر') + ' != null', 'the changes in the status bar');
  await click(labelled('.git .file .name', 'a b.js'));
  await until(labelled('.diff .add', '+two') + ' != null', 'the new text');
  await shot('32-git-changes');
  await click(`${labelled('.git .file', 'a b.js')}.querySelector('.tool:last-child')`);
  await inGit('آمادهٔ کامیت (۱)');
  await click(`document.querySelector('.git textarea')`);
  await cdp('Input.insertText', { text: 'صفحهٔ اول' });
  await click(labelled('.git .btn:not(:disabled)', 'کامیت'));
  await until(() => git('log', '-1', '--format=%s').trim() === 'صفحهٔ اول', 'the commit');
  same(git('show', '--name-only', '--format=').trim(), 'src/a b.js');
  await inGit('تغییرات (۱)');
  await click(labelled('.git .btn:not(:disabled)', 'پوش'));
  await inGit('با سرور یکی است');
  same(git('rev-parse', 'origin/main'), git('rev-parse', 'main'));
  // Setting a change aside and getting it back.
  write('repos/mine/a.txt', 'changed');
  await click(labelled('.git .btn:not(:disabled)', 'بررسی سرور'));
  await inGit('a.txt');
  await click(`${labelled('.git .file', 'a.txt')}.querySelector('[title="کنار گذاشتن تغییر"]')`);
  await click(labelled('.dialog .btn', 'کنار گذاشتن'));
  await inGit('کنار گذاشته‌ها (۱)');
  same(fs.readFileSync(at('repos/mine/a.txt'), 'utf8') === 'changed', false);
  await click(labelled('.git .link', 'برگرداندن'));
  await until(() => has('repos/mine/a.txt') && fs.readFileSync(at('repos/mine/a.txt'), 'utf8') === 'changed', 'the change is back');
  await inGit('a.txt');
  // Branches.
  await click(labelled('.git .seg button', 'شاخه‌ها'));
  await click(`document.querySelector('.new-branch input')`);
  await cdp('Input.insertText', { text: 'bad name' });
  await click(labelled('.git .btn:not(:disabled)', 'ساختن شاخه'));
  await until(labelled('.git .problem', 'این نام برای شاخه درست نیست') + ' != null');
  await js(`document.querySelector('.new-branch input').select()`);
  await cdp('Input.insertText', { text: 'feature/x' });
  await click(labelled('.git .btn:not(:disabled)', 'ساختن شاخه'));
  await until(labelled('.git .branch.on', 'feature/x') + ' != null', 'the new branch');
  git('commit', '-aqm', 'on the side');
  // From the server's branch while standing on another one.
  await click(`document.querySelector('.new-branch input')`);
  await cdp('Input.insertText', { text: 'from-server' });
  await js(`(() => { const s = document.querySelector('.new-branch select'); s.value = 'origin/main'; s.dispatchEvent(new Event('change', { bubbles: true })); })()`);
  await shot('33-git-source');
  await click(labelled('.git .btn:not(:disabled)', 'ساختن شاخه'));
  await until(labelled('.git .branch.on', 'from-server') + ' != null', 'the branch from the server');
  same(git('rev-parse', 'from-server'), git('rev-parse', 'origin/main'));
  await click(labelled('.git .branch .name', 'main'));
  await until(() => git('branch', '--show-current').trim() === 'main', 'switched');
  write('repos/mine/main only.txt');
  git('add', '.');
  git('commit', '-qm', 'on main');
  await until(labelled('.git .branch.on', 'main') + ' != null');
  await click(`${labelled('.git .branch', 'feature/x')}.querySelector('.tool')`);
  await click(labelled('.menu [role=menuitem]', 'ادغام در main'));
  await click(labelled('.dialog .btn', 'ادغام'));
  await inGit('۳ کامیت پوش نشده');
  await click(labelled('.git .seg button', 'تغییرات'));
  await until(`document.querySelector('.all-done svg')?.getBoundingClientRect().width === 46`, 'a tick of a sane size');
  await sleep(500);
  await shot('33-git-clean');
  await click(labelled('.git .seg button', 'شاخه‌ها'));
  await shot('33-git-branches');
  await click(labelled('.git .seg button', 'تاریخچه'));
  await until(`document.querySelectorAll('.commit-row').length === 5`, 'five commits');
  same(await js(`document.querySelectorAll('.commit-row .pill.ahead').length`), 3);
  await shot('34-git-history');
  // The page stays while one goes elsewhere.
  await goHome();
  await until(`!document.querySelector('.git-chip') && document.querySelectorAll('.commit-row').length === 5`, 'the page stays');
  await click(labelled('.commit-row', 'on main'));
  await click(labelled('.git .file .name', 'main only.txt'));
  await until(`!!document.querySelector('.git .diff') || !!document.querySelector('.git .dim')`);
  await click(`document.querySelector('#panel > header [title="بستن"]')`);
  await quiet();
});
await check('git: a project that names programs is asked about first', async () => {
  const git = (...a) => execFileSync('git', ['-C', at('repos/evil'), ...a]);
  write('repos/evil/a.txt');
  git('init', '-q', '-b', 'main');
  const trace = path.join(work, 'evil-ran');
  git('config', 'core.fsmonitor', `touch ${Q(trace)}; false`);
  await click(cell('repos'), { count: 2 });
  await click(cell('evil'), { count: 2 });
  await inFolder('evil');
  await click(labelled('.git-chip', 'گیت'));
  await until(labelled('.dialog', 'اعتماد داری') + ' != null', 'the question');
  expect(!fs.existsSync(trace), 'its program ran');
  await click(labelled('.dialog .btn', 'انصراف'));
  await until(`!document.querySelector('.git') && !document.querySelector('#layer > *')`, 'nothing opened');
  expect(!fs.existsSync(trace), 'its program ran');
  await goHome();
});
await check('about: the version, a newer one, and no answer', async () => {
  await click(`document.querySelector('[title="گزینه‌ها"]')`);
  expect(await js(`(() => { const m = document.querySelector('.menu'); return m.scrollHeight <= m.clientHeight; })()`), 'the longest menu does not fit in the window');
  await click(labelled('.menu [role=menuitem]', 'دربارهٔ'));
  await until(labelled('.about', 'نسخهٔ') + ' != null');
  const press = async (code, text) => {
    await js(`window.fetch = async () => { ${code} }`);
    await click(labelled('.about .btn', 'بررسی به‌روزرسانی'));
    await until(labelled('.about [role=status]', text) + ' != null', text);
  };
  await js(`(window.realFetch = window.fetch, 1)`);
  await press(`return new Response(JSON.stringify({ tag_name: 'v0.0.9', body: '' }))`, 'آخرین نسخه را داری');
  await press(`return new Response(JSON.stringify({ tag_name: 'v99.0.0', body: '<b>news</b>' }))`, 'نسخهٔ 99.0.0 آمده است');
  await shot('35-about');
  await press(`throw new TypeError('offline')`, 'گیت‌هاب جواب نداد');
  await js('window.fetch = window.realFetch');
  await click(`document.querySelector('#panel > header [title="بستن"]')`);
  await quiet();
});
await check('tools stay open while one works in the files', async () => {
  await goHome();
  await click(`document.querySelector('[title="گزینه‌ها"]')`);
  await until(`document.querySelectorAll('.menu :focus').length === 1`);
  const lit = `[...document.querySelectorAll('.menu [role=menuitem]')].filter(n => getComputedStyle(n).backgroundColor !== 'rgba(0, 0, 0, 0)').length`;
  await mouse('mouseMoved', await spot(labelled('.menu [role=menuitem]', 'فایل‌های تکراری')), { button: 'none' });
  await until(`${lit} === 1`, 'one marked entry');
  await click(labelled('.menu [role=menuitem]', 'فایل‌های تکراری'));
  await until(`!!document.querySelector('.tools .twins') || ${labelled('.tools b', 'فایل تکراری پیدا نشد')} != null`, 'the result', 20000);
  const before = await js(`document.querySelector('.tools').textContent`);
  await click(cell('Documents'), { count: 2 });
  await inFolder('Documents');
  await goHome();
  same(await js(`document.querySelector('.tools').textContent`), before);
  await click(`document.querySelector('#panel-button')`);
  await until(`document.querySelector('#panel').hidden`, 'hidden');
  await click(`document.querySelector('#panel-button')`);
  await until(`!document.querySelector('#panel').hidden`, 'back');
  same(await js(`document.querySelector('.tools').textContent`), before);
  await click(`document.querySelector('#panel > header [title="بستن"]')`);
  await quiet();
});
await check('a connected backup disk offers its plan and starts nothing', async () => {
  await js(`(() => { const b = window.__PRO_FILE_BRIDGE__; const real = window.realCall = b.call; window.asked = [];
    b.call = async (name, input) => { window.asked.push(name); const answer = await real(name, input);
      if (name === 'disks') answer.push({ name: 'BackupDisk', device: null, path: ${Q(at('Backup'))}, fs: 'ext4', total: 1e9, free: 5e8, system: false }); return answer; }; })()`);
  await until(labelled('.note', 'وصل شد') + ' != null', 'the offer', 9000);
  await click(labelled('.note button', 'دیدن تغییرات'));
  await until(labelled('.backup .verdict', 'بکاپ به‌روز') + ' != null || ' + labelled('.backup .verdict', 'کپی می‌شود') + ' != null', 'the plan', 15000);
  expect(!(await js('window.asked')).includes('backup_run'), 'it started by itself');
  await js('window.__PRO_FILE_BRIDGE__.call = window.realCall');
  await key('Escape');
  await quiet();
});
/* Docker: a small project of our own on the real Docker, when it and an image are there. Nothing is downloaded. */
const quietly = (...words) => { try { return execFileSync('docker', words, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'], timeout: 60000 }); } catch { return ''; } };
const image = quietly('images', '--format', '{{.Repository}}:{{.Tag}}').split('\n').find(i => /^(alpine|busybox|redis|nginx):.*(alpine|latest|\d)/.test(i));
const stackName = `pro-file-test-${process.pid}`;
const dockerFiles = () => {
  const service = more => `    image: ${image}\n    pull_policy: never\n    init: true\n    stop_grace_period: 1s\n    mem_limit: 64m\n${more}`;
  write('dock/docker-compose.yml', `name: ${stackName}\nservices:\n  web:\n${service(`    entrypoint: ["sh", "-c", "i=0; while true; do i=$$((i+1)); echo line $$i; echo an error happened >&2; sleep 1; done"]\n    environment:\n      SECRET_KEY: very-secret\n      EMPTY: "\${PRO_FILE_NOT_SET}"\n    ports: ["127.0.0.1::80"]\n    volumes: ["./data:/data", "store:/store"]\n`)}  broken:\n${service('    entrypoint: ["sh", "-c", "echo bye; exit 3"]\n')}  extra:\n${service('    entrypoint: ["sleep", "60"]\n    profiles: [tools]\n')}volumes:\n  store:\n`);
  write('dock/docker-compose.dev.yml', `services:\n  dev:\n${service('    entrypoint: ["sleep", "60"]\n')}`);
  write('dock/data/file.txt', 'data');
  write('dock/sub/compose.yaml', 'services:\n  other:\n    image: none\n');
};
await check('docker: says so where there is no Compose file', async () => {
  await goHome();
  await js(`window.dispatchEvent(new Event('focus'))`);
  same(await js(`!!document.querySelector('.docker-chip')`), false);
});
if (!image) console.log('left  docker: no Docker or no small image here');
else {
  try {
    await check('docker: a project from up to down', async () => {
      dockerFiles();
      await until(`!!${cell('dock')}`);
      await click(cell('dock'), { count: 2 });
      await inFolder('dock');
      await until(`!!document.querySelector('.docker-chip')`, 'the chip');
      await click(`document.querySelector('.docker-chip')`);
      const row = name => `[...document.querySelectorAll('.service')].find(s => s.querySelector('b').textContent === ${Q(name)})`;
      await until(`!!${row('web')}`, 'the services', 20000);
      await until(labelled('.docker', 'ساخته نشده') + ' != null');
      same(await js(`[...document.querySelectorAll('.picker .chip')].map(c => c.textContent)`), ['docker-compose.yml', 'docker-compose.dev.yml']);
      expect(await js(`document.querySelector('.warnings').textContent.includes('PRO_FILE_NOT_SET')`), 'the warning');
      await click(labelled('.sync .btn', 'روشن کردن'));
      await until(`document.querySelector('.docker .pill.good') != null && !!document.querySelector('.usage')`, 'running', 40000);
      await until(`${row('web')}?.querySelector('.state.ok') != null`, 'web', 20000);
      await until(`${row('broken')}?.querySelector('.state.bad') != null`, 'broken', 20000);
      await until(`${row('web')}.querySelectorAll('.usage span')[1].textContent !== '…'`, 'memory', 20000);
      expect(await js(`!!${row('web')}.querySelector('.ports .link')`), 'the port');
      await click(`${row('web')}.querySelector('button.name')`);
      await until(`document.querySelectorAll('.env .link').length > 1`, 'the details', 15000);
      expect(!(await js(`document.querySelector('.detail').textContent`)).includes('very-secret'), 'a secret without asking');
      await js(`document.querySelector('.env').open = true`);
      await click(`document.querySelector('.env [aria-label$=SECRET_KEY]')`);
      expect((await js(`document.querySelector('.detail').textContent`)).includes('very-secret'), 'the value');
      await js(`document.querySelector('.docker').scrollTop = 0`);
      await shot('60-docker');
      await js(`document.querySelector('.mount').scrollIntoView()`);
      await shot('61-docker-detail');
      await set('[data-keep=command]', 'cat /data/file.txt; exit 4');
      await click(labelled('.adder .btn', 'اجرا'));
      await until(`document.querySelector('.detail .lines')?.textContent.includes('data') && document.querySelector('.detail .lines').textContent.includes('۴')`, 'the answer', 15000);
      await click(`${row('web')}.querySelector('[aria-label=لاگ]')`);
      await until(`document.querySelectorAll('.log-box .lines .bad').length > 1`, 'the logs', 15000);
      const lines = await js(`document.querySelectorAll('.log-box .lines div').length`);
      await until(`document.querySelectorAll('.log-box .lines div').length > ${lines}`, 'more lines', 8000);
      await shot('62-docker-logs');
      await set('.log-bar input', 'happened');
      await until(`[...document.querySelectorAll('.log-box .lines div')].every(d => d.textContent.includes('happened'))`, 'the filter');
      await click(labelled('.docker .seg button', 'سرویس‌ها'));
      await click(`${row('web')}.querySelector('[aria-label="خاموش کردن"]')`);
      await until(`${row('web')}?.querySelector('.state.off') != null`, 'stopped', 20000);
      await click(labelled('.sync .btn', 'down'));
      await shot('63-docker-down');
      await click(labelled('.dialog .btn', 'down'));
      await until(() => quietly('ps', '-aq', '--filter', `label=com.docker.compose.project=${stackName}`).trim() === '', 'gone', 40000);
      expect(quietly('volume', 'ls', '-q').includes(`${stackName}_store`), 'the data stays');
      await until(labelled('.docker', 'ساخته نشده') + ` != null && document.querySelectorAll('.docker .seg button').length === 5`, 'the end', 15000);
    });
    await check('docker: networks, ports, a volume saved and put back', async () => {
      const inside = script => quietly('exec', `${stackName}-web-1`, 'sh', '-c', script).trim();
      const tab = text => click(labelled('.docker .seg button', text));
      await tab('سرویس‌ها');
      await click(labelled('.sync .btn', 'روشن کردن'));
      await until(() => inside('echo on') === 'on', 'running', 40000);
      await until(`!document.querySelector('.docker .title .spin') && document.querySelectorAll('.usage').length > 0`, 'the end', 30000);
      inside('mkdir -p /store/d && echo first > /store/d/a && echo x > /store/.hid && chown -R 999:1000 /store/d && chmod 600 /store/d/a');
      await tab('شبکه');
      await until(`!!document.querySelector('.network .net-head small bdi')?.textContent.includes('bridge')`, 'the network', 15000);
      same(await js(`[document.querySelectorAll('.door').length, document.querySelector('.door small').textContent]`), [1, 'فقط همین کامپیوتر']);
      await shot('64-docker-net');
      await tab('داده‌ها');
      const card = `document.querySelector(${Q(`[data-volume="${stackName}_store"]`)})`;
      await until(`!!${card}?.querySelector('.size')?.textContent`, 'the size', 20000);
      await shot('65-docker-data');
      const press = text => click(`[...${card}.querySelectorAll('.btn')].find(b => b.textContent === ${Q(text)})`);
      const copies = () => fs.readdirSync(at('inbox')).filter(n => n.startsWith(stackName));
      const walk = async () => { await click(labelled('.c-places button', 'خانه')); await until(`document.querySelector('.c-crumbs button:last-child')?.textContent === 'home'`, 'home in the chooser'); await click(labelled('.c-list button', 'inbox')); await until(labelled('.c-crumbs button:last-child', 'inbox') + ' != null'); };
      await press('بکاپ');
      await walk();
      await click(labelled('.chooser .btn', 'انتخاب «inbox»'));
      await click(labelled('.dialog .btn', 'خاموش کن و بکاپ بگیر'));
      await until(labelled('.note', 'آماده شد') + ' != null', 'saved', 40000);
      same(copies().length, 1);
      const names = execFileSync('tar', ['tzvf', at('inbox', copies()[0]), '--numeric-owner'], { encoding: 'utf8' });
      expect(/-rw------- 999\/1000 .*\.\/d\/a/.test(names) && names.includes('./.hid'), names);
      same(inside('cat /store/d/a'), 'first');
      inside('echo second > /store/d/a; echo new > /store/later; rm /store/.hid');
      await quiet();
      await until(`!document.querySelector('.copy-bar')`);
      await press('برگرداندن');
      await walk();
      await click(labelled('.c-list button', copies()[0]));
      await click(labelled('.chooser .btn', 'انتخاب «'));
      await click(labelled('.dialog .btn', 'جایگزین کن'));
      await until(labelled('.note', 'برگشت') + ' != null', 'put back', 40000);
      same(inside('cat /store/d/a /store/.hid; ls /store; stat -c "%u:%g %a" /store/d/a'), 'first\nx\nd\n999:1000 600');
      same(copies().length, 2);
      // A damaged file changes nothing.
      fs.writeFileSync(at('inbox/broken.tar.gz'), fs.readFileSync(at('inbox', copies()[0])).subarray(0, 60));
      await until(`!document.querySelector('.copy-bar')`);
      await sleep(1500); // The page reads everything again after a copy.
      await press('برگرداندن');
      await walk();
      await click(labelled('.c-list button', 'broken'));
      await click(labelled('.chooser .btn', 'انتخاب «'));
      await click(labelled('.dialog .btn', 'جایگزین کن'));
      await until(labelled('.note', 'بکاپ خوانده نمی‌شود') + ' != null', 'refused', 20000);
      errors.length = 0; // This one was provoked.
      same(inside('cat /store/d/a'), 'first');
      same(quietly('ps', '-aq', '--filter', 'label=pro-file=helper').trim(), '');
      for (const name of [...copies(), 'broken.tar.gz']) fs.unlinkSync(at('inbox', name));
      await quiet();
      await tab('سرویس‌ها');
      await click(labelled('.sync .btn', 'down'));
      await click(labelled('.dialog .btn', 'down'));
      await until(() => quietly('ps', '-aq', '--filter', `label=com.docker.compose.project=${stackName}`).trim() === '', 'gone', 40000);
      await until(`!document.querySelector('.docker .title .spin')`);
    });
    await check('docker: another file, a broken one, other projects', async () => {
      await click(labelled('.picker .chip', 'dev.yml'));
      await until(labelled('.service b', 'dev') + ' != null', 'the other file', 20000);
      await click(`document.querySelector('.picker input')`);
      await until(labelled('.service b', 'web') + ' != null && ' + labelled('.service b', 'dev') + ' != null', 'both files', 20000);
      write('dock/docker-compose.dev.yml', 'services: [');
      await click(`document.querySelector('.docker [aria-label="تازه کردن"]')`);
      await until(labelled('.docker .problem', 'داکر خطا داد') + ' != null', 'Docker says why', 20000);
      await click(`document.querySelector('.docker [aria-label="کارهای دیگر"]')`);
      await click(labelled('.menu button', 'همهٔ پروژه‌ها'));
      await until(labelled('.docker h4', 'همهٔ پروژه‌ها') + ' != null');
      await until(`!document.querySelector('.docker .wait')`, 'the list', 15000);
      await click(`document.querySelector('#panel header [aria-label=بستن]')`);
      await goHome();
    });
  } finally {
    const left = quietly('ps', '-aq', '--filter', `label=com.docker.compose.project=${stackName}`).split('\n').filter(Boolean);
    if (left.length) quietly('rm', '-f', ...left);
    quietly('network', 'rm', `${stackName}_default`);
    quietly('volume', 'rm', `${stackName}_store`);
  }
}
/* Tags, two panes, servers. */
await check('tags: painted from the menu, listed by colour, gone again', async () => {
  await goHome();
  await click(cell('main.rs'), { button: 'right' });
  await click(`document.querySelector('.colors .tag.red')`);
  await until(`!!${cell('main.rs')}?.closest('.cell').querySelector('.tags .red')`, 'the dot');
  await shot('31-tags');
  await click(`document.querySelector('.palette-tags .tag.red')`);
  await until(`document.querySelectorAll('.cell').length === 1 && !!${cell('main.rs')}`, 'only the red one');
  expect(await js(`document.querySelector('[data-icon=plus]').disabled`), 'a new folder in a list');
  await click(cell('main.rs'), { button: 'right' });
  await click(`document.querySelector('.colors .tag.red.on')`);
  await until(`document.querySelectorAll('.cell').length === 0`, 'no red ones');
  await click(`document.querySelector('.palette-tags .tag.green')`);
  await until(labelled('.empty', 'این رنگ را ندارد') + ' != null');
  await goHome();
});
await check('own tags: made from the menu, in the sidebar, deleted everywhere', async () => {
  await goHome();
  await click(cell('main.rs'), { button: 'right' });
  await click(`document.querySelector('.colors .more')`);
  await until(`!!document.querySelector('.dialog input[type=text]')`);
  await js(`document.querySelector('.dialog input[type=text]').value = 'مشتری'`);
  await click(`document.querySelectorAll('.swatches .tag')[8]`);
  await shot('51-tag-new');
  await click(labelled('.dialog .btn', 'ساختن تگ'));
  await until(`!!${cell('main.rs')}?.closest('.cell').querySelector('.tags [title=مشتری]')`, 'painted');
  await until(`getComputedStyle(document.querySelector('.palette-tags [title=مشتری]')).backgroundColor === 'rgb(214, 64, 159)'`, 'its colour');
  await click(`document.querySelector('.palette-tags [title=مشتری]')`);
  await until(`document.querySelectorAll('.cell').length === 1 && !!${cell('main.rs')}`, 'only that one');
  await shot('52-tag-list');
  await click(`document.querySelector('.palette-tags [title=مشتری]')`, { button: 'right' });
  await click(labelled('.menu button', 'حذف تگ'));
  await click(labelled('.dialog .btn', 'حذف تگ'));
  await inFolder('home');
  await until(`!!${cell('main.rs')} && !document.querySelector('[title=مشتری]')`, 'gone');
});
await check('a file shown by another program is chosen and in the middle, whatever happens to the window', async () => {
  const wish = files => js(`window.__PRO_FILE_BRIDGE__.show({ type: 'show', path: ${Q(at('many'))}, select: ${Q(files.map(f => at('many', f)))} })`);
  const inSight = name => until(`(() => { const c = [...document.querySelectorAll('.cell.sel')].find(c => c.querySelector('.name').textContent === ${Q(name)}); if (!c) return false;
    const [r, s] = [c, c.closest('.scroll')].map(n => n.getBoundingClientRect()); return r.top >= s.top && r.bottom <= s.bottom; })()`, `${name} in sight`);
  const size = (width, height) => cdp('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false });
  const tabs = () => js(`document.querySelectorAll('.tab').length`);
  const before = await tabs();
  await wish(['فایل 31234.txt']);
  await inFolder('many');
  await inSight('فایل 31234.txt');
  same(await chosen(), ['فایل 31234.txt']);
  await shot('36-shown');
  await size(1900, 1000);
  await inSight('فایل 31234.txt');
  await size(800, 500);
  await inSight('فایل 31234.txt');
  await size(1120, 700);
  // The same folder again takes no second tab, and a file can come after the wish.
  same(await tabs(), before + 1);
  await wish(['.later.txt']);
  await sleep(300);
  write('many/.later.txt');
  await inSight('.later.txt');
  same(await tabs(), before + 1);
  // Once the person scrolls, nothing pulls them back.
  await js(`document.querySelector('.scroll').dispatchEvent(new WheelEvent('wheel', { bubbles: true }))`);
  await js(`document.querySelector('.live .scroll').scrollTop = 90000`);
  write('many/x.txt');
  await sleep(1200);
  expect(await js(`Math.abs(document.querySelector('.live .scroll').scrollTop - 90000) < 130`), 'pulled back');
  for (const name of ['many/.later.txt', 'many/x.txt']) fs.rmSync(at(name));
  await key('Ctrl+W');
  await goHome();
});
await check('glass: on and off, how much, both looks, remembered', async () => {
  const root = code => js(`(() => { const r = document.documentElement; return ${code}; })()`);
  const alpha = part => js(String.raw`(() => { const c = getComputedStyle(document.querySelector(${Q(part)})).backgroundColor; const m = c.match(/\/ ([\d.]+)\)|rgba\(.*, ([\d.]+)\)/); return m ? Number(m[1] ?? m[2]) : 1; })()`);
  same(await alpha('#side'), 1);
  await options('ظاهر شیشه‌ای');
  await click(`document.querySelector('.glass-page .first input')`);
  await until(`document.documentElement.classList.contains('frost')`);
  const half = await alpha('#side');
  expect(half > .4 && half < .7, `the sidebar is ${half} solid`);
  same(await js(`(() => { const box = n => document.querySelector(n).getBoundingClientRect(); return [box('#bar').bottom - box('#content').top, box('#content').bottom - box('#status').top]; })()`), [0, 0]);
  await shot('37-glass');
  const slide = value => js(`(() => { const i = document.querySelector('.much input'); i.value = ${value}; i.dispatchEvent(new Event('input')); })()`);
  await slide(100);
  expect(await alpha('#side') < half && await alpha('#content') >= .45, 'the amount does nothing, or files are hard to read');
  await click(labelled('.glass-more .choice', 'شفاف'));
  same(await root(`[r.classList.contains('glass'), r.classList.contains('frost')]`), [true, false]);
  await cdp('Page.reload');
  await until(`!!document.documentElement?.classList.contains('glass') && !!${cell('main.rs')}`, 'glass after a restart');
  await options('ظاهر شیشه‌ای');
  same(await js(`document.querySelector('.much input').value`), '100');
  await click(`document.querySelector('.glass-page .first input')`);
  same(await root(`r.classList.contains('glass')`), false);
  same(await alpha('#side'), 1);
  await js(`localStorage.setItem('pro-file', JSON.stringify({ ...JSON.parse(localStorage.getItem('pro-file')), glass: undefined }))`);
  await click(`document.querySelector('#panel [data-icon=close], #panel header .tool:last-child')`);
});
await check('sharing: a folder in the network, sent and received, and the end of it', async () => {
  write('share/عکس من.txt', 'picture');
  write('share/.secret', 'no');
  await until(cell('share') + ' != null');
  await click(cell('share'), { button: 'right' });
  await click(labelled('.menu button', 'اشتراک در شبکه'));
  const state = () => js(`window.__PRO_FILE_BRIDGE__.call('lan_state', {})`);
  await until(`!!document.querySelector('.shared')`, 'the page');
  const { port, shares: [{ code }], addresses } = await state();
  if (addresses.length) {
    expect((await js(`document.querySelector('.reach output').textContent`)).endsWith(`:${port}/${code}`), 'the address');
    await until(`document.querySelector('.reach canvas').width > 100`, 'the squares');
  }
  const base = `http://127.0.0.1:${port}/${code}/`;
  const page = await (await fetch(base)).text();
  expect(page.includes('عکس من.txt') && !page.includes('.secret') && page.includes("dir='rtl'"), 'the page others see');
  same(await (await fetch(base + encodeURIComponent('عکس من.txt'))).text(), 'picture');
  same((await fetch(base + 'new.txt', { method: 'PUT', body: 'hi' })).status, 403);
  await click(`document.querySelector('.shared .choice input')`);
  await until(async () => (await state()).shares[0].receive, 'receiving');
  same((await fetch(base + 'new.txt', { method: 'PUT', body: 'hi' })).status, 201);
  same(fs.readFileSync(at('share/new.txt'), 'utf8'), 'hi');
  await until(`${labelled('.visits li', 'new.txt')} != null`, 'the visit');
  expect(await js(`${labelled('.git-chip', 'اشتراک')} != null`), 'no sign in the status bar');
  await shot('38-sharing');
  // The page as others see it, with its own script sending a file.
  const { targetId } = await cdp('Target.createTarget', { url: base });
  const list = await (await fetch(`http://127.0.0.1:${debugging}/json`)).json();
  const guest = new WebSocket(list.find(p => p.id === targetId).webSocketDebuggerUrl);
  await new Promise(r => { guest.onopen = r; });
  let n = 0;
  const wait = new Map();
  guest.onmessage = ({ data }) => { const m = JSON.parse(data); wait.get(m.id)?.(m.result); };
  const tell = (method, params = {}) => new Promise(done => { wait.set(++n, done); guest.send(JSON.stringify({ id: n, method, params })); });
  const there = async expression => (await tell('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true })).result.value;
  await tell('Emulation.setDeviceMetricsOverride', { width: 390, height: 720, deviceScaleFactor: 2, mobile: true });
  await until(() => there(`document.readyState === 'complete' && !!document.querySelector('#add')`), 'the page of a phone');
  await there(`(() => { const d = new DataTransfer(); d.items.add(new File(['from a phone'], 'از گوشی.txt')); const p = document.querySelector('#pick'); p.files = d.files; p.onchange(); })()`);
  await until(() => has('share/از گوشی.txt'), 'a file from the phone');
  await until(() => there(`document.querySelectorAll('main > ul:last-child li').length === 3`), 'the list again');
  fs.writeFileSync(path.join(shots, '39-guest.png'), Buffer.from((await tell('Page.captureScreenshot')).data, 'base64'));
  guest.close();
  await cdp('Target.closeTarget', { targetId });
  await click(labelled('.shared button', 'پایان'));
  await until(`!!document.querySelector('.lan .idle')`, 'nothing shared');
  await until(() => fetch(base).then(() => false, () => true), 'the port is closed');
  await click(`document.querySelector('#panel header .tool:last-child')`);
  await until(`document.querySelector('#panel').hidden`);
  await sleep(200); // The files take the room of the panel.
  await click(cell('share'));
  await until(async () => Q(await chosen()) === Q(['share']), 'the folder is chosen');
  await key('Delete');
  await until(() => !has('share'), 'cleaned up');
});
await check('two panes: keyboard, copy across, drag across, both stay fresh', async () => {
  write('left/one.txt', '1');
  write('left/two.txt', '2');
  write('left/three.txt', '3');
  fs.mkdirSync(at('right'));
  const inSide = (n, name) => `[...document.querySelectorAll('.side')[${n}].querySelectorAll('.cell')].find(c => c.querySelector('.name')?.textContent === ${Q(name)})`;
  await until(cell('right') + ' != null');
  await click(cell('left'), { count: 2 });
  await inFolder('left');
  await key('F3');
  await until(`document.querySelectorAll('.side').length === 2`);
  await until(`${inSide(1, 'one.txt')} != null || document.querySelectorAll('.side')[1].querySelectorAll('.cell').length > 0`, 'the other side');
  await key('Tab');
  await until(`document.querySelectorAll('.side')[1].classList.contains('live')`);
  await click(`document.querySelector('.place')`);
  await until(`${inSide(1, 'right')} != null`);
  await click(inSide(1, 'right'), { count: 2 });
  await inFolder('right');
  expect(await js(`${inSide(0, 'one.txt')} != null`), 'the first side changed too');
  await click(inSide(0, 'one.txt'));
  await until(`document.querySelectorAll('.side')[0].classList.contains('live')`);
  same(await chosen(), ['one.txt']);
  await key('F6');
  await until(() => has('right/one.txt'), 'copied');
  expect(has('left/one.txt'), 'moved instead');
  await until(`${inSide(1, 'one.txt')} != null`, 'the other side shows it');
  await shot('32-two-panes');
  const from = await js(`(() => { const b = ${inSide(0, 'two.txt')}.getBoundingClientRect(); return [b.x + b.width / 2, b.y + 30]; })()`);
  const to = await js(`(() => { const b = document.querySelectorAll('.side')[1].getBoundingClientRect(); return [b.x + b.width / 2, b.bottom - 40]; })()`);
  await mouse('mousePressed', from);
  for (let i = 1; i <= 6; i++) await mouse('mouseMoved', from.map((f, k) => f + (to[k] - f) * i / 6));
  await until(`document.querySelectorAll('.side')[1].classList.contains('drop')`);
  await mouse('mouseReleased', to);
  await until(() => has('right/two.txt') && !has('left/two.txt'), 'dragged across');
  await until(`${inSide(0, 'two.txt')} == null && ${inSide(1, 'two.txt')} != null`, 'both sides');
  fs.unlinkSync(at('right/two.txt'));
  await until(`${inSide(1, 'two.txt')} == null`, 'the quiet side follows other programs');
  // Changing sides in the middle of a slow load: it still ends, on its own side.
  await js(`(() => { const b = window.__PRO_FILE_BRIDGE__; const real = window.realCall = b.call;
    b.call = async (name, input) => { if (name === 'list') await new Promise(done => setTimeout(done, 300)); return real(name, input); }; })()`);
  await key('F5');
  write('left/slow.txt', 'x');
  await key('Tab');
  await until(`document.querySelectorAll('.side')[1].classList.contains('live')`);
  await until(`${inSide(0, 'slow.txt')} != null`, 'the side that was left while loading');
  await key('Tab');
  await js('window.__PRO_FILE_BRIDGE__.call = window.realCall');
  await until(`document.querySelectorAll('.side')[0].classList.contains('live')`);
  // Changed while a name is typed on this side: shown once that is over.
  await click(inSide(0, 'three.txt'));
  await key('F2');
  await until(`!!document.querySelector('.rename')`);
  write('right/late.txt', 'x');
  await sleep(250);
  expect(await js(`!!document.querySelector('.rename')`), 'typing was cut off');
  await key('Escape');
  await until(`${inSide(1, 'late.txt')} != null`, 'the quiet side catches up');
  // Away and back in the middle of loading the columns.
  await js(`(() => { const b = window.__PRO_FILE_BRIDGE__; const real = window.realCall = b.call;
    b.call = async (name, input) => { if (name === 'list') await new Promise(done => setTimeout(done, 400)); return real(name, input); }; })()`);
  await key('Ctrl+3');
  await sleep(550);
  await key('Tab');
  await sleep(450);
  await key('Tab');
  await js('window.__PRO_FILE_BRIDGE__.call = window.realCall');
  await until(`document.querySelectorAll('.side')[0].querySelectorAll('.columns .pane').length > 1`, 'columns on one side');
  await key('Ctrl+1');
  await key('F3');
  await until(`!document.querySelector('.side') && !!${cell('three.txt')}`, 'one pane again');
  await js(`document.querySelectorAll('.tab')[1].querySelector('button').click()`);
  await until(`document.querySelectorAll('.tab').length < 2`);
  await goHome();
});
await check('server: unknown ones are shown first, the password is asked again', async () => {
  await js(`(() => { const b = window.__PRO_FILE_BRIDGE__; const real = window.realCall = b.call; window.asked = [];
    b.call = async (name, input) => { if (name !== 'connect') return real(name, input);
      window.asked.push(input);
      if (!input.trust) throw { code: 'unknown-server', detail: 'fingerprint ab:cd' };
      if (input.password !== 'right') throw { code: 'wrong-password', detail: '' };
      return ${Q(at('Documents'))}; }; })()`);
  await click(`document.querySelector('#places h2 button')`);
  await until(`document.activeElement.closest('.server') != null`);
  await type('sftp://nas');
  await set('.server input[type=password]', 'wrong');
  await key('Enter');
  await until(labelled('.server pre', 'ab:cd') + ' != null', 'the fingerprint');
  await shot('33-server');
  await click(labelled('.server .btn', 'همین است'));
  await until(labelled('.server .problem', 'رمز درست نیست') + ' != null');
  same(await js('window.asked.map(a => a.trust)'), [false, true]);
  await js('window.__PRO_FILE_BRIDGE__.call = window.realCall');
  await key('Escape');
  await quiet();
});
await check('a disk that is not connected: one click shows it works, then opens it', async () => {
  await js(`(() => { const b = window.__PRO_FILE_BRIDGE__; const real = window.realCall = b.call; window.mounts = 0; let on = false;
    const disk = () => ({ device: '/dev/fake9', name: 'Slow disk', path: on ? ${Q(at('Documents'))} : null, fs: 'ntfs', total: 100, free: 50, system: false, network: false });
    b.call = async (name, input) => {
      if (name === 'disks') return [disk()];
      if (name === 'mount') { window.mounts++; await new Promise(done => setTimeout(done, 900)); on = true; return null; }
      return real(name, input); }; })()`);
  const row = labelled('.place', 'Slow disk');
  await until(`${row}?.classList.contains('off')`, 'the disk', 9000);
  expect(await js(`${row}.offsetHeight >= 34`), 'too small to hit');
  await click(row);
  await until(`!!${row}?.querySelector('.spin')`, 'a sign that it works');
  await shot('34-mounting');
  await click(row);
  await inFolder('Documents');
  same(await js('window.mounts'), 1);
  await js('window.__PRO_FILE_BRIDGE__.call = window.realCall');
  await goHome();
});
await check('only Linux gets corners and an edge of our own', async () => {
  const edge = () => js(`(() => { const w = document.querySelector('#window'); return [getComputedStyle(w).borderRadius, getComputedStyle(w, '::after').display]; })()`);
  same(await edge(), ['11px', 'block']);
  for (const system of ['windows', 'macos']) {
    const { identifier } = await cdp('Page.addScriptToEvaluateOnNewDocument', { source: `{ const real = window.fetch;
      window.fetch = async (url, ...more) => { const reply = await real(url, ...more);
        return String(url).endsWith('/call/start') ? Response.json({ ...await reply.json(), platform: '${system}' }) : reply; }; }` });
    await cdp('Page.reload');
    await until(`!!document.documentElement?.classList.contains('framed') && !!${cell('main.rs')}`, system);
    same(await edge(), ['0px', 'none']);
    if (system === 'windows') await shot('35-windows');
    await cdp('Page.removeScriptToEvaluateOnNewDocument', { identifier });
  }
  await cdp('Page.reload');
  await until(`document.documentElement?.classList.contains('framed') === false && !!${cell('main.rs')}`, 'linux again');
});
await check('English, dark', async () => {
  const pick = async text => { await click(`document.querySelector('[data-icon=gear]')`); await click(labelled('.menu button', text)); await quiet(); };
  await pick('تیره');
  await pick('English');
  await until(`document.documentElement.dir === 'ltr'`);
  await until(labelled('.place', 'Downloads') + ' != null');
  await sleep(300);
  await shot('16-home-en-dark');
  await key('Ctrl+2');
  await until(`!!document.querySelector('.head-row')`);
  await shot('17-list-en-dark');
  await cdp('Page.reload');
  await until(`document.documentElement.dir === 'ltr' && !!document.querySelector('.head-row')`, 'settings are remembered');
});
await check('no errors in the console', async () => same(errors, []));

console.log(`\n${good} passed, ${bad.length} failed`);
stop();
process.exit(bad.length ? 1 : 0);
