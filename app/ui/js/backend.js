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
