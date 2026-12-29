/** Builds an element. Text always goes in as text, never as HTML: file names are untrusted. */
export function el(tag, props = {}, ...children) {
  const [name, ...classes] = tag.split('.');
  const node = document.createElement(name);
  if (classes.length) node.className = classes.join(' ');
  for (const [key, value] of Object.entries(props)) {
    if (value == null || value === false) continue;
    if (key.startsWith('on')) node.addEventListener(key.slice(2), value);
    else if (key in node && key !== 'role') node[key] = value;
    else node.setAttribute(key, value === true ? '' : value);
  }
  node.append(...children.flat(Infinity).filter(c => c != null && c !== false));
  return node;
}

/** Runs when a field is left for another place in this window. Going to another
 * window is not leaving it, and changing the keyboard layout looks the same here. */
export function onLeave(input, run) {
  input.addEventListener('blur', () => { if (document.activeElement !== input) run(); });
}

export const $ = selector => document.querySelector(selector);
