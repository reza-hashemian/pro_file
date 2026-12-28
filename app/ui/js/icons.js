const NS = 'http://www.w3.org/2000/svg';

function svg(box, body, cls) {
  const holder = document.createElementNS(NS, 'svg');
  holder.setAttribute('viewBox', box);
  holder.setAttribute('aria-hidden', 'true');
  if (cls) holder.setAttribute('class', cls);
  holder.innerHTML = body; // Constants from this file only.
  return holder;
}

const line = d => `<path d="${d}" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>`;
const GLYPHS = {
  back: line('M10 3 5 8l5 5'), forward: line('m6 3 5 5-5 5'), up: line('M8 13V3M4 7l4-4 4 4'),
  tiles: line('M2.5 2.5h4v4h-4zM9.5 2.5h4v4h-4zM2.5 9.5h4v4h-4zM9.5 9.5h4v4h-4z'),
  list: line('M2.5 4h11M2.5 8h11M2.5 12h11'), cols: line('M2 3h12v10H2zM6 3v10M10 3v10'),
  gear: line('M2 4.5h7M12 4.5h2M2 11.5h2M7 11.5h7') + '<circle cx="10.5" cy="4.5" r="1.6" fill="none" stroke="currentColor" stroke-width="1.5"/><circle cx="5.5" cy="11.5" r="1.6" fill="none" stroke="currentColor" stroke-width="1.5"/>',
  plus: line('M2 4.2A1.2 1.2 0 0 1 3.2 3h2.6l1.5 1.6h5.5A1.2 1.2 0 0 1 14 5.8v6a1.2 1.2 0 0 1-1.2 1.2H3.2A1.2 1.2 0 0 1 2 11.8zM8 7v4M6 9h4'),
  add: line('M8 3.5v9M3.5 8h9'), server: line('M2.5 3h11v4h-11zM2.5 9h11v4h-11zM5 5h.5M5 11h.5'), two: line('M2 3h12v10H2zM8 3v10'),
  close: line('m4 4 8 8M12 4l-8 8'), minus: line('M3 8h10'), full: line('M3.5 8.5v4h4M12.5 7.5v-4h-4'),
  pause: line('M5.5 4v8M10.5 4v8'), play: '<path d="M5 3.5v9l7-4.5z" fill="currentColor"/>',
  eject: line('M8 3 3.5 8.5h9zM3.5 12h9'), sort: line('m3 10 5-5 5 5'),
  home: line('M2.5 7.5 8 3l5.5 4.5M4 6.8V13h8V6.8'), desktop: line('M2 3h12v8H2zM6 13.5h4'),
  documents: line('M4 2h5l3 3v9H4zM9 2v3h3'), downloads: line('M8 3v7M5 7.5 8 10.5l3-3M3 13h10'),
  pictures: line('M2 3h12v10H2zM2 11l3.5-3.5L9 11l2-2 3 2.5') + '<circle cx="10.5" cy="5.8" r="1" fill="currentColor"/>',
  music: line('M6 12V4l7-1.5v8') + '<circle cx="4.5" cy="12" r="1.6" fill="currentColor"/><circle cx="11.5" cy="10.6" r="1.6" fill="currentColor"/>',
  videos: line('M2 4h8.5v8H2zM10.5 7 14 5v6l-3.5-2'), disk: line('M2 5.5A1.5 1.5 0 0 1 3.5 4h9A1.5 1.5 0 0 1 14 5.5v5a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 2 10.5zM10.5 8h1'),
  trash: line('M3 4.5h10M6.5 4.5V3h3v1.5M4.2 4.5 5 13.5h6l.8-9M7 7v4M9 7v4'),
};
export const glyph = (name, cls) => svg('0 0 16 16', GLYPHS[name], cls);

const KINDS = {
  image: ['#30a46c', 'png jpg jpeg gif webp bmp svg heic tif tiff ico psd'],
  video: ['#e5484d', 'mp4 mkv mov avi webm m4v flv ts'],
  audio: ['#d6409f', 'mp3 wav flac ogg m4a aac opus'],
  code: ['#0a6ae0', 'js jsx tsx py rs c h cpp hpp cs java kt go rb php swift sh bash zsh ps1 bat lua r dart vue svelte sql ipynb'],
  web: ['#e0730a', 'html htm css scss xml'],
  data: ['#12908e', 'json toml yaml yml ini env csv tsv db sqlite sqlite3 lock conf'],
  text: ['#6b6b76', 'txt md rst log srt tex'],
  doc: ['#2b5fc4', 'doc docx odt rtf pages epub'],
  sheet: ['#1f8a4c', 'xls xlsx ods numbers'],
  slides: ['#cf5a1e', 'ppt pptx odp key'],
  pdf: ['#d13438', 'pdf'],
  archive: ['#9a7414', 'zip tar gz xz bz2 zst rar 7z deb rpm appimage iso dmg jar apk'],
  font: ['#7a4fd0', 'ttf otf woff woff2'],
};
const BY_EXT = new Map(Object.entries(KINDS).flatMap(([kind, [, list]]) => list.split(' ').map(e => [e, kind])));

export function extension(name) {
  const dot = name.lastIndexOf('.');
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : '';
}

export function kindOf(item) {
  if (item.kind === 'dir') return 'folder';
  if (item.kind !== 'file') return item.kind;
  return BY_EXT.get(extension(item.name)) ?? 'other';
}

export const hasThumb = item =>
  item.kind === 'file' && /\.(png|jpe?g|gif|webp|bmp|svg)$/i.test(item.name) && item.size > 0;

const LINK = '<g><circle cx="50" cy="50" r="10" fill="#fff" stroke="#8a8f99"/><path d="M46 54l8-8M48 45.500h6.500v6.500" fill="none" stroke="#333" stroke-width="2"/></g>';
const PAGE = '<path d="M14 6a4 4 0 0 1 4-4h20l12 12v44a4 4 0 0 1-4 4H18a4 4 0 0 1-4-4z" fill="#fff" stroke="#b4b8c0"/><path d="M38 2v12h12" fill="#e6e9ee" stroke="#b4b8c0"/>';

export function fileIcon(item) {
  let body;
  if (item.kind === 'dir') {
    body = '<path d="M4 15a5 5 0 0 1 5-5h14l6 6h26a5 5 0 0 1 5 5v8H4z" fill="#3590dd"/><rect x="4" y="21" width="56" height="35" rx="5" fill="#5bb2f4"/><path d="M8 22h48" stroke="#fff" stroke-opacity=".5"/>';
  } else {
    const kind = kindOf(item);
    const color = KINDS[kind]?.[0];
    const ext = extension(item.name).replace(/[^a-z0-9]/g, '').slice(0, 4).toUpperCase();
    body = PAGE;
    if (color) body += `<rect x="9" y="36" width="34" height="16" rx="4" fill="${color}"/><text x="26" y="48" text-anchor="middle" font-family="sans-serif" font-size="11" font-weight="700" fill="#fff">${ext}</text>`;
    if (item.kind === 'broken') body += '<path d="M24 28l16 16M40 28 24 44" stroke="#d13438" stroke-width="4" stroke-linecap="round"/>';
  }
  return svg('0 0 64 64', body + (item.link != null ? LINK : ''));
}
