// Part hands (browser lane): using a page. The page fills the window; pointer, wheel and every key but Escape go to it,
// and the board gets none of them until the hands are let go.
//
// The server gives this window a lease, and everything sent names it, together with the picture it was aimed at. The
// window does not remember what is held down for the server's sake: the server does, and lets go of it on every way
// out, so that one message, or none at all when the connection is lost, is enough.

/** Where the page in hands lies among the things Escape closes. A revealed page is the same. */
const LAYER = 10;
/** The least time between two movements of the pointer that are sent, in milliseconds. */
const PACE = 16;

/**
 * The point of the page under a point of the window. `rect` is where the page is drawn, `[x, y, w, h]` in window
 * pixels, and `size` is the page's own size in its points, as its pictures say.
 */
export function toPage([sx, sy], [x, y, w, h], [pw, ph]) {
  return [((sx - x) / w) * pw, ((sy - y) / h) * ph];
}

/** Where a page of `size` is drawn in a room `[x, y, w, h]`: as large as fits, at the top, in the middle. */
export function fit([x, y, w, h], [pw, ph]) {
  const scale = Math.min(w / pw, h / ph);
  return [x + (w - pw * scale) / 2, y, pw * scale, ph * scale];
}

/** The keys that are held beside another, as the browser counts them. */
const mods = event => (event.altKey ? 1 : 0) | (event.ctrlKey ? 2 : 0) | (event.metaKey ? 4 : 0) | (event.shiftKey ? 8 : 0);

/** What a key writes, if it writes something. */
function written(event) {
  if (event.ctrlKey || event.metaKey) return null;
  if (event.key === 'Enter') return '\r';
  return [...event.key].length === 1 ? event.key : null;
}

export const hands = {
  /** The name of the page this window has the hands of, or `null`. Board mode and hands mode exclude each other. */
  page: null,
  /** The lease the server gave for it. Input has to name it. */
  lease: null,
  /** The page this window has asked for and not heard of yet. */
  asked: null,
  /** The picture that is drawn: `{ document, frame, size }`. Input is aimed at it, and without one there is none. */
  shown: null,
  /** Where it is drawn in the window. */
  rect: null,
  /** The buttons that went down here and have not come up. */
  buttons: new Set(),

  /** Called once. `where` stands in for the window in tests. */
  start(pages, where = globalThis) {
    Object.assign(this, { page: null, lease: null, asked: null, asking: 0, dropped: new Set(), shown: null, rect: null, moved: null, pacing: false, last: null, layer: null, picture: null, sink: null, space: null, where });
    this.buttons.clear();
    // Before the canvas and the words hear a key.
    where.addEventListener?.('keydown', event => this.key(pages, event, true), true);
    where.addEventListener?.('keyup', event => this.key(pages, event, false), true);
    // Whoever looks away lets go: nothing stays held in a page that nobody watches.
    where.addEventListener?.('blur', () => this.leave(pages));
    where.addEventListener?.('resize', () => { this.space = this.room(); this.lay(); });
    // Whatever gives the focus back to the words while a page is used, such as a sheet that closes: it stays with the
    // page, so that dictated words never go to the assistant by mistake.
    where.addEventListener?.('focusin', event => {
      if (this.lease != null && event.target?.id === 'words') this.sink?.focus?.({ preventScroll: true });
    }, true);
  },

  /**
   * The room a page in hands gets: the window down to where the conversation is when nothing is said. It is measured
   * when the hands are taken and when the window changes, not while words come and go, so that the page keeps still.
   */
  room() {
    const { innerWidth: wide, innerHeight: high } = this.where ?? {};
    const words = this.where?.document?.getElementById?.('heard')?.getBoundingClientRect?.().top;
    return [0, 0, wide, words > high / 2 ? words : high];
  },

  /** What a double-click on a tile and "use the page NAME" mean: asks the server for the hands of this page. */
  take(pages, name) {
    if (this.page === name || this.asked === name) return;
    const holder = pages.known.get(name)?.hands;
    if (holder != null && holder !== pages.viewer) return pages.notice('Another window is using this page.', 5000);
    this.leave(pages);
    const [, , wide, high] = this.space = this.room();
    // `ask` numbers the request, so that a refusal says which one it answers.
    if (pages.send({ type: 'hands', page: name, room: [wide, high], ask: this.asking + 1 })) [this.asked, this.asking] = [name, this.asking + 1];
    // Without a connection this says why not.
    else pages.reveal(name);
  },

  /** Every way out ends here: Escape, the word, a blur. Releases what is held and tells the server. Does nothing without the hands. */
  leave(pages) {
    // What was asked for and has not come is not wanted any more: `heard` gives it back when it comes.
    this.asked = null;
    if (this.lease == null) return;
    this.drop(pages, this.lease);
    this.exit(pages);
  },

  /** Gives a lease back, and remembers that it did: the server's word that this lease is over answers nothing else. */
  drop(pages, lease) {
    if (pages.send({ type: 'release', lease })) this.dropped.add(lease);
  },

  /** Sends the page back or loads it again, `how` being `back` or `reload`. Does nothing without the hands. */
  travel(pages, how) {
    if (this.lease != null) pages.send({ type: 'navigate', lease: this.lease, how });
  },

  /** The connection is gone, and with it the lease. Nothing can be told to the server any more. */
  lost(pages) {
    this.asked = null;
    this.dropped.clear();
    this.exit(pages);
  },

  /** Everything the server says on the pages' socket, after the spine has read it: `lease`, `refused`, `pages`. */
  heard(pages, message) {
    if (message.type === 'lease' && message.lease != null) {
      // Hands that were not asked for, or not any more since the window was left: they are given back at once.
      if (message.page !== this.asked && message.page !== this.page) return void this.drop(pages, message.lease);
      this.enter(pages, message);
    } else if (message.type === 'lease' && this.dropped.delete(message.ended)) {
      // The end of a lease this window gave back itself. Whatever it has asked for since is still on its way.
    } else if (message.type === 'lease' && (message.page === this.page || message.page === this.asked)) {
      // A lease that ended before this window heard of it leaves what was asked for after it alone.
      if (this.lease != null && message.ended != null && message.ended !== this.lease) return;
      this.asked = null;
      this.exit(pages, message.why);
    }
    // Only the answer to the latest request: an older one that was refused late says nothing of the one that waits.
    if (message.type === 'refused' && message.what === 'hands' && message.ask === this.asking) this.asked = null;
    // A page that was covered, by whomever, is not in anybody's hands.
    if (message.type === 'pages' && this.page != null && pages.known.get(this.page)?.covered) {
      // The server ends the lease as well and says so after this: that answers nothing that is asked for meanwhile.
      this.dropped.add(this.lease);
      this.exit(pages);
    }
  },

  /** A live picture that may be drawn. Only the newest counts, and each is acknowledged, so that the next one comes. */
  frame(pages, header, bitmap) {
    pages.send({ type: 'ack', frame: header.frame });
    const old = this.shown && header.frame < this.shown.frame;
    if (this.lease == null || header.page !== this.page || old || !this.picture) return bitmap.close?.();
    const { picture } = this;
    if (picture.width !== bitmap.width || picture.height !== bitmap.height) Object.assign(picture, { width: bitmap.width, height: bitmap.height });
    picture.getContext('2d').drawImage(bitmap, 0, 0);
    bitmap.close?.();
    this.shown = { document: header.document, frame: header.frame, size: header.size };
    this.lay();
  },

  /** The hands are this window's: the page takes the window, and the words give up the focus. */
  enter(pages, { page, lease }) {
    Object.assign(this, { page, lease, asked: null, shown: null, rect: null, moved: null, last: null });
    this.buttons.clear();
    this.layer ??= build(this, pages);
    if (!this.layer) return;
    this.layer.hidden = false;
    this.layer.dataset.layer = LAYER;
    if (pages.talk) pages.talk.away = true;
    this.where?.document?.activeElement?.blur?.();
    this.sink.focus?.({ preventScroll: true });
    pages.notice(`${page}: your hands. Escape or "done" lets go.`, 4000);
  },

  /** Back to the board, here and now. The picture is overwritten, not only hidden. */
  exit(pages, why) {
    const had = this.lease != null;
    Object.assign(this, { page: null, lease: null, shown: null, rect: null, moved: null, last: null });
    this.buttons.clear();
    if (!had) return;
    if (this.picture) Object.assign(this.picture, { width: 1, height: 1 });
    if (this.layer) {
      this.layer.hidden = true;
      delete this.layer.dataset.layer;
    }
    if (pages.talk) pages.talk.away = false;
    this.where?.document?.getElementById?.('words')?.focus?.({ preventScroll: true });
    if (why) pages.notice(why, 7000);
    pages.wake?.();
  },

  /** Puts the picture where it fits in the room as it is now, so that a point of the window still means the same point of the page. */
  lay() {
    if (!this.shown || !this.picture) return;
    const [x, y, w, h] = this.rect = fit(this.space ?? this.room(), this.shown.size);
    Object.assign(this.picture.style, { left: `${x}px`, top: `${y}px`, width: `${w}px`, height: `${h}px` });
  },

  /** Sends input, aimed at the picture that is drawn. Returns whether it went. */
  input(pages, more) {
    if (this.lease == null || !this.shown) return false;
    return pages.send({ type: 'input', lease: this.lease, document: this.shown.document, frame: this.shown.frame, ...more });
  },

  /** Sends the latest movement, if one waits. Everything else calls this first, so that the order stays. */
  flush(pages) {
    const moved = this.moved;
    this.moved = null;
    if (moved) this.input(pages, moved);
  },

  /** The pointer on the page: `kind` is `move`, `down` or `up`. */
  pointer(pages, event, kind) {
    if (this.lease == null || !this.shown || !this.rect) return;
    event.preventDefault?.();
    const at = toPage([event.clientX, event.clientY], this.rect, this.shown.size), [wide, high] = this.shown.size;
    const inside = at[0] >= 0 && at[1] >= 0 && at[0] <= wide && at[1] <= high;
    if (kind === 'move') {
      // Beside the page there is nothing to point at, unless something is being dragged out of it.
      if (!inside && !this.buttons.size) return;
      this.moved = { kind, at, mods: mods(event) };
      if (this.pacing) return;
      this.pacing = true;
      (pages.later ?? setTimeout)(() => { this.pacing = false; this.flush(pages); }, PACE);
      return;
    }
    const { button } = event;
    if (kind === 'down') {
      if (!inside || !(button >= 0 && button <= 2)) return;
      this.sink?.focus?.({ preventScroll: true });
      this.layer?.setPointerCapture?.(event.pointerId);
      this.buttons.add(button);
      // A second press at the same place soon after is a double click to the page.
      const now = event.timeStamp ?? 0, last = this.last;
      const again = last && last.button === button && now - last.time < 500 && Math.hypot(at[0] - last.at[0], at[1] - last.at[1]) < 6;
      this.last = { button, at, time: now, count: again ? Math.min(last.count + 1, 3) : 1 };
    } else if (!this.buttons.delete(button)) return;
    this.flush(pages);
    this.input(pages, { kind, at, button, count: this.last?.count ?? 1, mods: mods(event) });
  },

  /** The pointer was taken away by the system: whatever is down comes up where it is. */
  cancel(pages, event) {
    for (const button of [...this.buttons]) this.pointer(pages, { clientX: event.clientX, clientY: event.clientY, button }, 'up');
  },

  /** The wheel scrolls the page and nothing else. */
  wheel(pages, event) {
    if (this.lease == null || !this.shown || !this.rect) return;
    event.preventDefault?.();
    const at = toPage([event.clientX, event.clientY], this.rect, this.shown.size);
    // A wheel that counts in lines says so.
    const lines = event.deltaMode === 1 ? 40 : 1;
    this.flush(pages);
    this.input(pages, { kind: 'wheel', at, by: [event.deltaX * lines, event.deltaY * lines], mods: mods(event) });
  },

  /**
   * A key, going down or coming up. With the hands it goes to the page and to nothing else. Escape never does: it is the
   * way out, and whoever closes things with it hears it. Returns whether the page took the key.
   */
  key(pages, event, down) {
    if (this.lease == null || event.key === 'Escape' || above(this.where)) return false;
    event.preventDefault();
    event.stopImmediatePropagation();
    if (event.isComposing) return true;
    this.flush(pages);
    const text = down ? written(event) : null;
    this.input(pages, { kind: 'key', down, key: event.key, code: event.code, vk: event.keyCode, text, repeat: Boolean(event.repeat), mods: mods(event) });
    return true;
  },

  /**
   * Words that arrive whole and not key by key, as dictation and other ways of writing without keys do. They land in a
   * field nobody sees, which has the focus while the page is used, and go on to wherever the page's own focus is.
   */
  written(pages, event, kind) {
    const { sink } = this;
    // What comes from the clipboard stays here: the page and the clipboard are kept apart for now.
    if (kind === 'beforeinput') return void (/^insertFrom(Paste|Drop|Yank)/.test(event.inputType ?? '') && event.preventDefault());
    if (kind === 'input' && event.isComposing) return;
    const text = sink.value;
    sink.value = '';
    if (!text) return;
    // The two ways out by word also work when the words arrive here as text, as dictation without a live conversation
    // sends them. They are whole pieces of their own then, and never typed into the page.
    const said = text.trim().toLowerCase().replace(/[.!]+$/, '');
    if (said === 'done') return this.leave(pages);
    if (said === 'hide the pages') return pages.cover();
    this.flush(pages);
    this.input(pages, { kind: 'text', text });
  },
};

/** Whether something is open above the page, which gets the keys then. */
function above(where) {
  return [...(where?.document?.querySelectorAll?.('[data-layer]') ?? [])].some(open => Number(open.dataset.layer) > LAYER);
}

/** The element the page in hands is drawn in. It lies in the element of the tiles and, unlike that, takes the pointer. */
function build(hands, pages) {
  const made = pages.host?.ownerDocument?.createElement;
  if (!made) return null;
  const make = tag => pages.host.ownerDocument.createElement(tag);
  const layer = make('div'), picture = make('canvas'), sink = make('textarea');
  layer.className = 'hands';
  layer.hidden = true;
  Object.assign(picture, { width: 1, height: 1 });
  Object.assign(sink, { tabIndex: -1, autocomplete: 'off', spellcheck: false, ariaLabel: 'Text for the page' });
  layer.append(picture, sink);
  pages.host.append(layer);
  Object.assign(hands, { picture, sink });
  for (const kind of ['beforeinput', 'input', 'compositionend']) sink.addEventListener?.(kind, event => hands.written(pages, event, kind));
  const on = (type, heard, how) => layer.addEventListener?.(type, heard, how);
  on('pointerdown', event => hands.pointer(pages, event, 'down'));
  on('pointermove', event => hands.pointer(pages, event, 'move'));
  on('pointerup', event => hands.pointer(pages, event, 'up'));
  on('pointercancel', event => hands.cancel(pages, event));
  on('wheel', event => hands.wheel(pages, event), { passive: false });
  on('contextmenu', event => event.preventDefault());
  return layer;
}
