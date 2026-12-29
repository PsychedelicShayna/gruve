// Part hands (browser lane): using a page. The page fills the window; pointer, wheel and every key but Escape go to it,
// and the board gets none of them until the hands are let go.
//
// skeleton: the seams are agreed and the bodies do the least: a double-click only reveals. The part builds the rest.

/**
 * The point of the page under a point of the window. `rect` is where the page is drawn, `[x, y, w, h]` in window
 * pixels, and `size` is the page's own size in its points, as its pictures say.
 */
export function toPage([sx, sy], [x, y, w, h], [pw, ph]) {
  return [((sx - x) / w) * pw, ((sy - y) / h) * ph];
}

export const hands = {
  /** The name of the page this window has the hands of, or `null`. Board mode and hands mode exclude each other. */
  page: null,
  /** The lease the server gave for it. Input has to name it. */
  lease: null,

  /** Called once. `where` stands in for the window in tests. */
  start(_pages, _where) {},

  /** What a double-click on a tile and "use the page NAME" mean. skeleton: only reveals the page. */
  take(pages, name) { pages.reveal(name); },

  /** Every way out ends here: Escape, the word, a blur. Releases what is held and tells the server. Must do nothing without the hands. */
  leave(_pages) {},

  /** Sends the page back or loads it again, `how` being `back` or `reload`. Must do nothing without the hands. */
  travel(_pages, _how) {},

  /** The connection is gone, and with it the lease. Nothing can be told to the server any more. */
  lost(_pages) { this.page = this.lease = null; },

  /** Everything the server says on the pages' socket, after the spine has read it: `lease`, `refused`, `pages`. */
  heard(_pages, _message) {},

  /** A live picture that may be drawn. Only the newest counts, and each is acknowledged. */
  frame(_pages, _header, bitmap) { bitmap.close?.(); },
};
