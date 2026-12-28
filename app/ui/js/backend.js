/** The only module that knows how the Rust side is reached. */
const tauri = window.__TAURI__;
const bridge = window.__PRO_FILE_BRIDGE__; // Only defined by the test bridge.

export class Failure extends Error {
  constructor({ code = 'other', path = '', detail = '' } = {}) {
    super(detail);
    Object.assign(this, { code, path, detail });
  }
}

export async function call(name, input = {}) {
  try {
    return await (bridge ? bridge.call(name, input) : tauri.core.invoke('call', { name, input }));
  } catch (error) {
    throw new Failure(typeof error === 'object' ? error : { detail: String(error) });
  }
}

export const onEvent = handler =>
  bridge ? bridge.listen(handler) : tauri.event.listen('pro-file', e => handler(e.payload));

/** `version` changes when the file does, so an old picture is never shown. */
export function picture(item, edge) {
  const query = `?edge=${edge}&v=${item.time}-${item.size}`;
  return (bridge ? bridge.picture(item.path) : tauri.core.convertFileSrc(item.path, 'preview')) + query;
}

/** The system clipboard: { paths, cut }. No paths when it holds something else. */
export const clipboard = bridge?.clipboard ?? {
  read: () => tauri.core.invoke('clipboard_read'),
  write: held => tauri.core.invoke('clipboard_write', { held }),
};

/** Goes on with a drag outside the window. Settles when it has ended. */
export const dragOut = paths => (bridge ? bridge.dragOut(paths) : tauri.core.invoke('drag_out', { paths }));

/** Files dragged in from other programs: { type: enter|over|drop|leave, paths, x, y }.
 * They come as plain paths; everywhere else in the window `%` starts an escaped byte. */
export function onDragIn(handler) {
  if (bridge) return bridge.onDragIn(handler);
  // Only Windows counts in real pixels of the screen.
  const scale = () => (navigator.userAgent.includes('Windows') ? devicePixelRatio : 1);
  return tauri.webview.getCurrentWebview().onDragDropEvent(({ payload: { type, paths, position } }) =>
    handler({ type, paths: paths?.map(path => path.replaceAll('%', '%25')), x: position && position.x / scale(), y: position && position.y / scale() }));
}

const shell = tauri?.window?.getCurrentWindow();
export const appWindow = {
  close: () => shell?.close(),
  /** Closes without asking `onClose` again. */
  destroy: () => shell?.destroy(),
  onClose: handler => shell?.onCloseRequested(handler),
  minimize: () => shell?.minimize(),
  toggleMaximize: () => shell?.toggleMaximize(),
  isMaximized: async () => (await shell?.isMaximized()) ?? false,
  onResized: handler => shell?.onResized(handler),
};
