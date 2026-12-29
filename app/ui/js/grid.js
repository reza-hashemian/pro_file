import { el } from './dom.js';
import { t, date, size } from './i18n.js';
import { fileIcon, hasCover, hasThumb, kindOf } from './icons.js';
import { dot } from './tags.js';
import { picture } from './backend.js';

const TILE = { w: 116, h: 122 };
const ROW = 26;
const PAD = 10;

/* Covers of films and PDFs: two at a time, the newest first, and none for
 * cells that were scrolled away meanwhile. */
const waiting = [];
let drawing = 0;
function later(image, src) {
  waiting.push([image, src]);
  setTimeout(nextCover); // Once the cell is in the page.
}
function nextCover() {
  while (drawing < 2 && waiting.length) {
    const [image, src] = waiting.pop();
    if (!image.isConnected) continue;
    drawing++;
    const done = () => { drawing--; nextCover(); };
    image.addEventListener('load', done, { once: true });
    image.addEventListener('error', done, { once: true });
    image.src = src;
  }
}

const rtl = () => document.documentElement.dir === 'rtl';

/**
 * Shows any number of files but keeps only the visible ones in the page, so a
 * folder with 50,000 files scrolls like one with 50.
 */
export class Grid {
  /** `mode` is tiles, list or simple (one column of names). */
  constructor(mode, host) {
    this.mode = mode;
    this.host = host; // { isSelected, isCut, thumbs, covers, cursor, resized }
    this.items = [];
    this.cells = new Map();
    this.perRow = 1;
    this.sheet = el('div.sheet-of');
    this.scroller = el('div.scroll', { tabIndex: 0, role: 'listbox', 'aria-multiselectable': 'true' }, this.sheet);
    this.scroller.addEventListener('scroll', () => this.later(), { passive: true });
    this.sizer = new ResizeObserver(() => this.layout());
    this.sizer.observe(this.scroller);
  }

  destroy() {
    this.sizer.disconnect();
  }

  setItems(items) {
    this.items = items;
    this.clear();
    if (this.scroller.isConnected) this.layout();
  }

  clear() {
    for (const cell of this.cells.values()) cell.remove();
    this.cells.clear();
  }

  layout() {
    const { scrollTop, clientWidth, clientHeight } = this.scroller;
    const [before, height] = [this.width, this.height ?? 0];
    const resized = before !== undefined && (clientWidth !== before || clientHeight !== height);
    // What to keep in sight: the chosen file if it was, or else the first row.
    const first = Math.max(0, Math.floor((scrollTop - this.top) / this.rowHeight)) * this.perRow;
    const cursor = resized ? this.host.cursor?.(this) ?? -1 : -1;
    const at = this.top + Math.floor(cursor / this.perRow) * this.rowHeight;
    const seen = cursor >= 0 && at + this.rowHeight > scrollTop && at < scrollTop + height;
    const columns = this.perRow;
    // Changing the height can add or remove the scroll bar, which changes the width.
    for (let i = 0; i < 2 && this.scroller.clientWidth !== this.width; i++) this.measure();
    this.setHeight();
    this.height = clientHeight;
    if (resized && columns !== this.perRow && scrollTop > 0) this.scroller.scrollTop = this.top + Math.floor(first / this.perRow) * this.rowHeight;
    if (seen) this.reveal(cursor);
    this.draw();
    if (resized) this.host.resized?.();
  }

  measure() {
    this.width = this.scroller.clientWidth;
    if (this.mode === 'tiles') {
      this.perRow = Math.max(1, Math.floor((this.width - 2 * PAD) / TILE.w));
      this.clear();
    }
    this.setHeight();
  }

  setHeight() {
    this.sheet.style.height = `${Math.ceil(this.items.length / this.perRow) * this.rowHeight + 2 * this.top}px`;
  }

  get rowHeight() { return this.mode === 'tiles' ? TILE.h : ROW; }
  get top() { return this.mode === 'tiles' ? PAD : 4; }
  /** Tiles share the leftover width, like the icon view on macOS. */
  get step() { return this.mode === 'tiles' ? (this.width - 2 * PAD) / this.perRow : this.width; }

  later() {
    this.frame ??= requestAnimationFrame(() => {
      this.frame = null;
      this.draw();
    });
  }

  draw() {
    const { scrollTop, clientHeight } = this.scroller;
    if (!clientHeight) return;
    const spare = 4;
    const firstRow = Math.max(0, Math.floor((scrollTop - this.top) / this.rowHeight) - spare);
    const lastRow = Math.ceil((scrollTop + clientHeight) / this.rowHeight) + spare;
    const from = firstRow * this.perRow;
    const to = Math.min(this.items.length, lastRow * this.perRow);
    for (const [i, cell] of this.cells) {
      if (i < from || i >= to) {
        cell.remove();
        this.cells.delete(i);
      }
    }
    for (let i = from; i < to; i++) {
      if (this.cells.has(i)) continue;
      const cell = this.make(i);
      this.cells.set(i, cell);
      this.sheet.append(cell);
    }
  }

  make(i) {
    const item = this.items[i];
    const pic = el('div.pic', {}, fileIcon(item));
    const slow = this.host.covers?.() && hasCover(item);
    if ((slow || hasThumb(item)) && this.host.thumbs(item)) {
      const image = el('img', { alt: '', draggable: false });
      // The same size everywhere, since a film is not drawn twice for nothing.
      const src = picture(item, slow || this.mode === 'tiles' ? 128 : 48);
      image.addEventListener('load', () => pic.firstChild.remove(), { once: true });
      image.addEventListener('error', () => image.remove(), { once: true });
      if (slow) later(image, src);
      else image.src = src;
      pic.append(image);
    }
    const name = el('div.name', { title: item.from ? `${item.from}/${item.name}` : item.name }, item.name);
    const tags = item.tags?.length && el('span.tags', {}, item.tags.map(tag => dot('i', tag)));
    const row = Math.floor(i / this.perRow);
    let cell;
    if (this.mode === 'tiles') {
      cell = el('div.cell.tile', {}, pic, name, tags);
      cell.style.insetInlineStart = `${PAD + (i % this.perRow) * this.step + (this.step - TILE.w) / 2}px`;
      cell.style.width = `${TILE.w}px`;
    } else {
      cell = el('div.cell.row', {}, el('div.c-name', {}, pic, name, tags));
      if (this.mode === 'list') {
        cell.append(
          el('div.c-time', {}, date(item.time)),
          el('div.c-size', {}, item.kind === 'file' && item.size != null ? size(item.size) : ''),
          el('div.c-kind', {}, t(kindOf(item))),
        );
      }
      cell.classList.toggle('odd', this.mode === 'list' && row % 2 === 1);
    }
    cell.style.top = `${this.top + row * this.rowHeight}px`;
    cell.style.height = `${this.rowHeight - (this.mode === 'tiles' ? 4 : 0)}px`;
    cell.dataset.i = i;
    cell.setAttribute('role', 'option');
    this.mark(cell, item);
    return cell;
  }

  mark(cell, item) {
    const selected = this.host.isSelected(item);
    cell.classList.toggle('sel', selected);
    cell.classList.toggle('cut', this.host.isCut(item));
    cell.classList.toggle('hid', item.hidden);
    cell.setAttribute('aria-selected', selected);
    const badge = this.host.badge?.(item);
    const old = cell.querySelector('.badge');
    if (old?.title === (badge?.title ?? undefined)) return;
    old?.remove();
    if (badge) cell.querySelector('.pic').append(el(`i.badge.${badge.kind}`, { title: badge.title }, badge.text));
  }

  /** After the selection changed. */
  refresh() {
    for (const [i, cell] of this.cells) this.mark(cell, this.items[i]);
  }

  /** Scrolls no further than needed, or puts the file in the middle. */
  reveal(i, middle = false) {
    const top = this.top + Math.floor(i / this.perRow) * this.rowHeight;
    const view = this.scroller;
    if (middle) view.scrollTop = top - (view.clientHeight - this.rowHeight) / 2;
    else if (top < view.scrollTop) view.scrollTop = top - this.top;
    else if (top + this.rowHeight > view.scrollTop + view.clientHeight) view.scrollTop = top + this.rowHeight - view.clientHeight + this.top;
    this.draw();
  }

  /** Mouse position inside the sheet; x counts from the start side. */
  point(event) {
    const box = this.sheet.getBoundingClientRect();
    return { x: rtl() ? box.right - event.clientX : event.clientX - box.left, y: event.clientY - box.top };
  }

  /** Indexes touched by a rectangle, computed so off-screen files count too. */
  within(a, b) {
    const [x1, x2] = [Math.min(a.x, b.x), Math.max(a.x, b.x)];
    const [y1, y2] = [Math.min(a.y, b.y), Math.max(a.y, b.y)];
    const hits = [];
    const firstRow = Math.max(0, Math.floor((y1 - this.top) / this.rowHeight));
    const lastRow = Math.floor((y2 - this.top) / this.rowHeight);
    const gap = this.mode === 'tiles' ? (this.step - TILE.w) / 2 + 14 : 0;
    const pad = this.mode === 'tiles' ? PAD : 0;
    for (let row = firstRow; row <= lastRow; row++) {
      for (let col = 0; col < this.perRow; col++) {
        const start = pad + col * this.step + gap;
        const i = row * this.perRow + col;
        if (i < this.items.length && start < x2 && start + this.step - 2 * gap > x1) hits.push(i);
      }
    }
    return hits;
  }
}
