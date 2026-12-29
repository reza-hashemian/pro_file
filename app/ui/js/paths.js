/* Paths as the system writes them: `/home/me` or `D:\Work`. */
let windows = false;

export const setPlatform = platform => { windows = platform === 'windows'; };

const parts = path => path.split(windows ? /[\\/]/ : '/').filter(Boolean);

/** The last part, or nothing for the root. */
export const baseName = path => parts(path).at(-1) ?? '';

export const isRoot = path => (windows ? parts(path).length < 2 : path === '/');

/** The folder that holds it. A root holds itself. */
export function parentOf(path) {
  if (isRoot(path)) return path;
  const up = path.replace(windows ? /[\\/]+[^\\/]*[\\/]*$/ : /\/+[^/]*\/*$/, '');
  if (!windows) return up || '/';
  return /^[a-z]:$/i.test(up) ? `${up}\\` : up;
}

/** `rel` as it is inside `folder`. */
export const joined = (folder, rel) => {
  const mark = windows ? '\\' : '/';
  if (!rel) return folder;
  return (folder.endsWith(mark) ? folder : folder + mark) + rel;
};

/** `path` is `folder` or lies inside it. */
export function isInside(path, folder) {
  const plain = text => (windows ? text.replaceAll('/', '\\').toLowerCase() : text);
  const [inner, outer] = [plain(path), plain(folder)];
  const mark = windows ? '\\' : '/';
  return inner === outer || inner.startsWith(outer.endsWith(mark) ? outer : outer + mark);
}
