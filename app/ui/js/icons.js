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
  order: line('M4.5 3v10M2 10.5l2.5 2.5 2.5-2.5M9 4h5M9 8h4M9 12h2.5'), file: line('M4 2h5l3 3v9H4zM9 2v3h3M8 7.5v4M6 9.5h4'),
  add: line('M8 3.5v9M3.5 8h9'), server: line('M2.5 3h11v4h-11zM2.5 9h11v4h-11zM5 5h.5M5 11h.5'), two: line('M2 3h12v10H2zM8 3v10'),
  glass: line('M2.5 3h11v10h-11zM5 9.500l3.500-4M7.500 10.500l3-3.500'), share: line('M1.800 6.300a8.800 8.800 0 0 1 12.400 0M4.200 9a5.400 5.400 0 0 1 7.600 0') + '<circle cx="8" cy="12" r="1.500" fill="currentColor"/>',
  panel: line('M2 3h12v10H2zM9.5 3v10M11.3 6h1M11.3 8.5h1'),
  eye: line('M1.5 8S4 3.7 8 3.7 14.5 8 14.5 8 12 12.3 8 12.3 1.5 8 1.5 8z') + '<circle cx="8" cy="8" r="1.8" fill="none" stroke="currentColor" stroke-width="1.5"/>',
  down: line('M8 3v10M4 9l4 4 4-4'), more: '<circle cx="3.5" cy="8" r="1.3" fill="currentColor"/><circle cx="8" cy="8" r="1.3" fill="currentColor"/><circle cx="12.5" cy="8" r="1.3" fill="currentColor"/>',
  branch: line('M5 5.5v5M11 7.2c0 2.6-6 1.4-6 3.3') + '<circle cx="5" cy="3.8" r="1.7" fill="none" stroke="currentColor" stroke-width="1.5"/><circle cx="5" cy="12.2" r="1.7" fill="none" stroke="currentColor" stroke-width="1.5"/><circle cx="11" cy="5.5" r="1.7" fill="none" stroke="currentColor" stroke-width="1.5"/>',
  archive: line('M2.500 6h11v7.500h-11zM2 3h12v3H2zM6.500 8.500h3'),
  tab: line('M2 12.5V6h4V3.5h6V6h2v6.5z'), undo: line('M5.5 3 2.5 6l3 3M2.5 6H10a3.5 3.5 0 0 1 0 7H6'),
  find: line('m10.5 10.5 3 3') + '<circle cx="7" cy="7" r="4.5" fill="none" stroke="currentColor" stroke-width="1.5"/>',
  backup: line('M13.5 8A5.5 5.5 0 1 1 11.7 4M13.5 2.5v3h-3M8 5v3l2 1.5'), space: line('M2 2.5h12v11H2zM8.5 2.5v11M8.5 8.5H14'),
  broom: line('M13.5 2.5 8.5 7.5M6.5 6l3.5 3.5-2.5 4L2.5 9z'), twins: line('M5.5 5.5h8v8h-8zM10.5 2.5h-8v8'),
  pulse: line('M1.5 8.5H4l2-5 3 9 2-4h3.5'), look: line('M3 5V3h2M11 3h2v2M13 11v2h-2M5 13H3v-2M8 6v4M6 8h4'),
  cut: line('m5.5 9.8 6-7.3M10.5 9.8l-6-7.3') + '<circle cx="4.5" cy="11.5" r="1.8" fill="none" stroke="currentColor" stroke-width="1.5"/><circle cx="11.5" cy="11.5" r="1.8" fill="none" stroke="currentColor" stroke-width="1.5"/>',
  paste: line('M5.5 3.5h-2v10h9v-10h-2M5.5 2.3h5v2.4h-5z'), pencil: line('m3 13 .8-3.2L10.7 3l2.3 2.3-6.8 6.9zM9 4.7 11.3 7'),
  info: line('M8 7.3v4M8 4.8v.1') + '<circle cx="8" cy="8" r="6" fill="none" stroke="currentColor" stroke-width="1.5"/>',
  terminal: line('M2 3h12v10H2zM4.5 6l2 2-2 2M8.5 10.3h3'), refresh: line('M13 8a5 5 0 1 1-1.5-3.6M13 2.5v3h-3'), check: line('m3 8.5 3.2 3.2L13 5'),
  light: line('M8 1.5v1.3M8 13.2v1.3M1.5 8h1.3M13.2 8h1.3M3.4 3.4l.9.9M11.7 11.7l.9.9M12.6 3.4l-.9.9M4.3 11.7l-.9.9') + '<circle cx="8" cy="8" r="2.8" fill="none" stroke="currentColor" stroke-width="1.5"/>',
  dark: line('M13 9.6A5.5 5.5 0 0 1 6.4 3 5.5 5.5 0 1 0 13 9.6z'), language: line('M2 4h7M5.5 2.5V4M8 4c-.6 2.6-2.4 4.6-5 5.8M3.7 6.5C4.6 8 6 9 7.8 9.7M8.3 13.5l2.7-6.5 2.7 6.5M9.2 11.5h3.6'),
  close: line('m4 4 8 8M12 4l-8 8'), minus: line('M3 8h10'), full: line('M3.5 8.5v4h4M12.5 7.5v-4h-4'),
  stop: line('M4 4h8v8H4z'), volume: line('M3 4.200c0-1.200 2.200-2.200 5-2.200s5 1 5 2.200-2.200 2.200-5 2.200-5-1-5-2.200zM3 4.200v7.600c0 1.200 2.200 2.200 5 2.200s5-1 5-2.200V4.200M3 8c0 1.200 2.200 2.200 5 2.200S13 9.200 13 8'), net: line('M5.500 2h5v3.500h-5zM1.500 10.500h4V14h-4zM10.500 10.500h4V14h-4zM8 5.500V8M3.500 10.500V8h9v2.500'), docker: line('M1.5 8.5h11.2c.9 0 1.600-.4 1.900-1.100M1.500 8.500c0 3 1.900 4.500 5 4.500 3.400 0 5.600-1.500 6.600-4.600M3 8.500V6.300h7.500v2.200M5.500 8.500V4h2.500v4.500M5.500 6.300H8'),
  pause: line('M5.5 4v8M10.5 4v8'), play: '<path d="M5 3.5v9l7-4.5z" fill="currentColor"/>',
  eject: line('M8 3 3.5 8.5h9zM3.5 12h9'), sort: line('m3 10 5-5 5 5'),
  home: line('M2.5 7.5 8 3l5.5 4.5M4 6.8V13h8V6.8'), desktop: line('M2 3h12v8H2zM6 13.5h4'),
  documents: line('M4 2h5l3 3v9H4zM9 2v3h3'), downloads: line('M8 3v7M5 7.5 8 10.5l3-3M3 13h10'),
  pictures: line('M2 3h12v10H2zM2 11l3.5-3.5L9 11l2-2 3 2.5') + '<circle cx="10.5" cy="5.8" r="1" fill="currentColor"/>',
  music: line('M6 12V4l7-1.5v8') + '<circle cx="4.5" cy="12" r="1.6" fill="currentColor"/><circle cx="11.5" cy="10.6" r="1.6" fill="currentColor"/>',
  videos: line('M2 4h8.5v8H2zM10.5 7 14 5v6l-3.5-2'), disk: line('M2 5.5A1.5 1.5 0 0 1 3.5 4h9A1.5 1.5 0 0 1 14 5.5v5a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 2 10.5zM10.5 8h1'),
  trash: line('M3 4.5h10M6.5 4.5V3h3v1.5M4.2 4.5 5 13.5h6l.8-9M7 7v4M9 7v4'),
};
export function glyph(name, cls) {
  const made = svg('0 0 16 16', GLYPHS[name], cls);
  // Without a style of its own it must not fill the page.
  made.setAttribute('width', 16);
  made.setAttribute('height', 16);
  return made;
}

const KINDS = {
  image: ['#30a46c', 'png jpg jpeg gif webp bmp svg heic tif tiff ico psd'],
  video: ['#e5484d', 'mp4 mkv mov avi webm m4v flv wmv mpg mpeg 3gp mts m2ts ogv'],
  audio: ['#d6409f', 'mp3 wav flac ogg m4a aac opus'],
  code: ['#0a6ae0', 'js jsx ts tsx py rs c h cpp hpp cs java kt go rb php swift sh bash zsh ps1 bat lua r dart vue svelte sql ipynb'],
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

/** Films and PDFs. Drawing them takes longer, so the person turns it on. */
export const hasCover = item => item.kind === 'file' && item.size > 0 && ['video', 'pdf'].includes(kindOf(item));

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
