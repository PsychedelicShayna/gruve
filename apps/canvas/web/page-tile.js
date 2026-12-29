// Page tiles: a web page as a thing on a board. The scene holds only a frame with the page's name. What the page shows
// comes on its own socket, to a window that was opened with the address the canvas printed, and is drawn in elements
// over the canvas, never on it. So a picture of the canvas, an export or a preview shows the blank frame by structure.
//
// This file is the spine: the code, the socket, the state of the pages and where their pictures go. Using a page is in
// page-hands.js, hiding it and the words about it are in page-cover.js.
import { coverHere, layered, mayDraw, merged, startCover, word } from './page-cover.js';
import { hands } from './page-hands.js';

/** The room above the picture, where the caption is, and beside and below it. The server's tile knows the same two. */
export const TOP = 44, PAD = 20;
const KEY = 'pages-code';

/**
 * The code that lets this window see pages. The canvas prints it behind its address; it is taken out of the address at
 * once, so that it is in no history and no copied link, and kept for this tab only, so that a reload still has it.
 */
export function takeCode({ location, history, storage }) {
  const found = /^#pages=([0-9a-f]+)$/.exec(location.hash || '');
  if (found) {
    storage.setItem(KEY, found[1]);
    history.replaceState(null, '', location.pathname + location.search);
  }
  return storage.getItem(KEY);
}

/** A picture as it travels: the length of a JSON header in four bytes, the header, the picture. `null` for anything else. */
export function unpack(buffer) {
  if (!(buffer instanceof ArrayBuffer) || buffer.byteLength < 4) return null;
  const length = new DataView(buffer).getUint32(0);
  if (4 + length > buffer.byteLength) return null;
  try {
    const header = JSON.parse(new TextDecoder().decode(new Uint8Array(buffer, 4, length)));
    return { header, bytes: new Uint8Array(buffer, 4 + length) };
  } catch { return null; }
}

/** What stands beside the name of a tile: how its page is, in a word or two. `me` is this window's number. */
export function caption(page, me, time = at => new Date(at).toTimeString().slice(0, 5)) {
  if (!page) return 'not connected';
  const also = page.note ? ` · ${page.note}` : '';
  // A page that cannot go on says why, covered or not: that is about the browser and not about what a page shows.
  if (page.stage === 'stopped') return `stopped · ${page.why}${also}`;
  // A covered tile says nothing of where its page is or tried to go, only what became of a page that is not open.
  if (page.covered) return 'covered' + (page.stage === 'asleep' ? also : '');
  if (page.hands != null) return (page.hands === me ? 'your hands' : 'in use') + also;
  if (page.at == null) return 'opening…';
  return time(page.at) + (page.changed ? ' · changed' : '') + also;
}

/**
 * Where a thing of a view is on the screen right now: `{ x, y, zoom, w, h, alpha, clip }`, the corner of its area, the
 * pixels per unit, its size in units, and the frame of its view. `null` if it is not there.
 */
export function placeOf(view, thing, now) {
  if (!view?.camera || !view.frame) return null;
  const actor = [...view.actors.values()].find(({ node, leaving }) => node.thing === thing && !leaving);
  if (!actor || (now < actor.start && !actor.from)) return null;
  // Where it is painted, which is not yet where it belongs while it glides.
  const pose = actor.done(now) ? null : actor.pose(now);
  const [cx, cy] = pose?.at ?? actor.node.at, [ax, ay, w, h] = actor.node.area;
  const [fx, fy, fw, fh] = view.frame, { zoom } = view.camera;
  const x = fx + fw / 2 + (cx + ax - view.camera.x) * zoom, y = fy + fh / 2 + (cy + ay - view.camera.y) * zoom;
  return { x, y, zoom, w, h, alpha: pose?.alpha ?? 1, clip: view.frame };
}

export class Pages {
  constructor() {
    this.known = new Map();      // what the server says of each page, by name, with what was covered here since
    this.pictures = new Map();   // the latest still of each page that may be shown: { header, bitmap }
    this.tiles = new Map();      // the element of each tile, by surface and thing
    this.viewer = null;          // this window's number, once it is let in
    this.code = null;
    this.socket = null;
    this.retry = 400;
  }

  /**
   * `host` is the element the tiles are drawn in, `wake()` asks for a new picture of the canvas, `notice(text, ms)`
   * tells the person something, and `talk` is the place for words, which gives up the focus while a page is used. The
   * rest stands in for the browser in tests.
   */
  start({ host, wake = () => {}, notice = () => {}, talk = {}, connect, decode, later = setTimeout, where = globalThis } = {}) {
    Object.assign(this, { host, wake, notice, talk, later });
    this.connect = connect ?? (() => new WebSocket(`ws://${where.location.host}/pages`));
    this.decode = decode ?? (({ header, bytes }) => createImageBitmap(new Blob([bytes], { type: header.kind })));
    this.code = takeCode({ location: where.location, history: where.history, storage: where.sessionStorage });
    startCover(this, where);
    hands.start(this, where);
    // The printed address opened in a tab that shows the canvas already changes only what follows the `#`.
    where.addEventListener?.('hashchange', () => this.coded(where));
    if (this.code) this.open();
  }

  /** The address may hold a new code: it is taken out, and the window comes in with it. */
  coded(where = globalThis) {
    const had = this.code, code = takeCode({ location: where.location, history: where.history, storage: where.sessionStorage });
    if (!code || code === had) return;
    this.code = code;
    // A connection with the old code starts again by itself when it closes.
    if (had) this.socket?.close();
    else this.open();
  }

  open() {
    const socket = this.socket = this.connect();
    socket.binaryType = 'arraybuffer';
    socket.onopen = () => { this.retry = 400; socket.send(JSON.stringify({ type: 'enrol', code: this.code })); };
    socket.onmessage = ({ data }) => this.hear(data);
    socket.onclose = () => {
      if (this.socket !== socket) return;
      // Nothing of a page stays on the screen without its connection.
      this.lost();
      if (this.code) this.later(() => this.open(), this.retry);
      this.retry = Math.min(this.retry * 1.6, 5000);
    };
  }

  /** Returns whether there is a connection to send it on. */
  send(message) {
    if (this.socket?.readyState !== 1) return false;
    this.socket.send(JSON.stringify(message));
    return true;
  }

  /** The connection is gone: every picture goes at once, and nothing is known any more. */
  lost() {
    this.viewer = null;
    hands.lost(this);
    this.wipe();
    this.known.clear();
    layered(this);
    this.wake();
  }

  hear(data) {
    if (typeof data !== 'string') return this.picture(unpack(data));
    const message = JSON.parse(data);
    if (message.type === 'enrolled') this.viewer = message.viewer;
    if (message.type === 'pages') this.told(message.pages);
    if (message.type === 'refused') {
      // A code from an earlier run of the canvas lets nobody in, and asking again changes nothing.
      if (message.what === 'enrol') { this.code = null; return this.socket.close(); }
      this.notice(message.why, 7000);
    }
    hands.heard(this, message);
    this.wake();
  }

  /** The server says how the pages are. What was covered here stays covered until the server has caught up. */
  told(pages) {
    const before = this.known;
    this.known = new Map(pages.map(page => [page.name, merged(before.get(page.name), page)]));
    for (const name of this.pictures.keys()) if (!mayDraw(this.known.get(name), this.pictures.get(name).header)) this.wipe(name);
    layered(this);
  }

  /** A picture has arrived. It is drawn only if its page is still as uncovered as when it was taken. */
  async picture(frame) {
    if (!frame || !mayDraw(this.known.get(frame.header.page), frame.header)) return;
    const { header } = frame, bitmap = await this.decode(frame);
    // Decoding takes a moment, in which the page may have been covered.
    if (!mayDraw(this.known.get(header.page), header)) return bitmap.close?.();
    if (header.live) return hands.frame(this, header, bitmap);
    // Two stills can be ready in the other order than they were taken in.
    const held = this.pictures.get(header.page)?.header;
    if (held && held.generation === header.generation && held.frame > header.frame) return bitmap.close?.();
    this.pictures.get(header.page)?.bitmap.close?.();
    this.pictures.set(header.page, { header, bitmap });
    for (const tile of this.tiles.values()) if (tile.page === header.page) tile.drawn = null;
    this.wake();
  }

  /** Removes the pictures of one page, or of all, from memory and from the screen. */
  wipe(name) {
    for (const [page, { bitmap }] of this.pictures) {
      if (name != null && page !== name) continue;
      bitmap.close?.();
      this.pictures.delete(page);
    }
    for (const tile of this.tiles.values()) if (name == null || tile.page === name) blank(tile);
  }

  /** Asks for a page to be shown. Only a window that was let in is heard. */
  reveal(name) {
    if (!this.send({ type: 'reveal', page: name })) this.notice(this.code ? 'The pages are not connected.' : 'This window cannot show pages. Open the address the canvas printed.', 7000);
  }

  /** Hides one page, or all: here and now first, and only then the server hears of it. */
  cover(name) {
    for (const [page, known] of this.known) if (name == null || page === name) coverHere(known);
    // Its own pixels go first. Letting go of the hands already tells the server something.
    this.wipe(name);
    hands.leave(this);
    layered(this);
    this.send(name == null ? { type: 'cover' } : { type: 'cover', page: name });
    this.wake();
  }

  /** Whether any page is shown in this window. */
  get revealed() { return [...this.known.values()].some(page => !page.covered); }

  /** The page of the tile under a point on the screen, or `null`. */
  at(view, sx, sy) {
    const thing = view?.hit?.(sx, sy)?.thing, tiles = view?.pages;
    return thing != null && tiles && Object.hasOwn(tiles, thing) ? tiles[thing] : null;
  }

  /** A double-click: on a tile it opens the page for the hands. Returns whether there was a tile. */
  opened(view, sx, sy) {
    const name = this.at(view, sx, sy);
    if (name == null) return false;
    hands.take(this, name);
    return true;
  }

  /** The server passes on words about pages that were said in this window. */
  word(message) { word(this, message); }

  /** Puts every tile's element where its frame is drawn. Called whenever the canvas was drawn. */
  place(views, now) {
    if (!this.host) return;
    const seen = new Set();
    for (const view of views) {
      for (const [thing, name] of Object.entries(view?.pages ?? {})) {
        const where = placeOf(view, thing, now);
        if (!where) continue;
        const key = `${view.id}/${thing}`;
        seen.add(key);
        let tile = this.tiles.get(key);
        if (!tile) this.tiles.set(key, tile = build(this.host, name));
        if (tile.page !== name) { tile.page = name; blank(tile); }
        lay(tile, where);
        const page = this.known.get(name), picture = this.pictures.get(name);
        const says = this.code || page ? caption(page, this.viewer) : 'not connected';
        if (tile.said !== says) tile.state.textContent = tile.said = says;
        if (picture && tile.drawn !== picture) paint(tile, picture);
      }
    }
    for (const [key, tile] of this.tiles) if (!seen.has(key)) { tile.element.remove(); this.tiles.delete(key); }
  }
}

function build(host, page) {
  const element = host.ownerDocument.createElement('div'), state = host.ownerDocument.createElement('span');
  const picture = host.ownerDocument.createElement('canvas');
  element.className = 'page';
  picture.hidden = true;
  element.append(state, picture);
  host.append(element);
  return { element, state, picture, page, drawn: null, said: null };
}

/** The element is as large as the tile in the surface's units and scaled like the surface, so its text scales, too. */
function lay({ element }, { x, y, zoom, w, h, alpha, clip: [cx, cy, cw, ch] }) {
  const cut = [(cy - y) / zoom, (x + w * zoom - cx - cw) / zoom, (y + h * zoom - cy - ch) / zoom, (cx - x) / zoom].map(v => `${Math.max(0, v)}px`);
  Object.assign(element.style, {
    width: `${w}px`, height: `${h}px`, opacity: alpha, transform: `translate(${x}px, ${y}px) scale(${zoom})`,
    // Beside another surface a tile ends where its own surface does.
    clipPath: `inset(${cut.join(' ')})`,
  });
}

function paint(tile, picture) {
  const { bitmap } = picture, { picture: canvas } = tile;
  Object.assign(canvas, { width: bitmap.width, height: bitmap.height, hidden: false });
  canvas.getContext('2d').drawImage(bitmap, 0, 0);
  tile.drawn = picture;
}

/** Takes the picture off a tile. Its pixels are overwritten, not only hidden. */
function blank(tile) {
  Object.assign(tile.picture, { width: 1, height: 1, hidden: true });
  tile.drawn = null;
}

/** The pages of this window. `app.js` starts it and tells it when the canvas was drawn. */
export const pages = new Pages();
