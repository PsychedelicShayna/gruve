// Part cover (browser lane): hiding the pages in this window, and the words about them.
//
// A page is covered here first and on the server afterwards: the pictures leave the screen before anything travels. Every
// picture carries the cover generation it was taken under, and a picture of an older generation is never drawn. A window
// that lost its connection knows no page any more, so it draws nothing until the server has said how the pages are, and
// the server covers every page for a window that comes in.
//
// Escape closes what is open on top. A page that is shown or used is an open thing of layer 10: with the hands the first
// Escape only lets go, the next covers every page, and while something of a higher layer is open Escape is not ours.
import { hands } from './page-hands.js';

/** Where a revealed page lies among the things Escape closes, as `data-layer` on the element of the tiles. */
export const LAYER = 10;

/** Whether a picture may be drawn: its page is known, uncovered, and still in the generation the picture was taken under. */
export function mayDraw(known, header) {
  return Boolean(known) && !known.covered && header.generation === known.generation && header.generation >= (known.least ?? 0);
}

/** Covers a page here and now. Until the server says so too, nothing of the generations so far is drawn. */
export function coverHere(known) {
  known.covered = true;
  known.least = Math.max(known.least ?? 0, known.generation + 1);
}

/**
 * What the server says of a page, with what this window covered since and what the server said before: an older state
 * does not uncover it again, in whatever order the states arrive.
 */
export function merged(before, told) {
  const least = before?.least ?? 0;
  return { ...told, least: Math.max(least, told.generation), covered: told.covered || told.generation < least };
}

/**
 * The page whose hands Escape has asked to let go. If they are still held at the next Escape, that one covers instead of
 * asking again, so that the way to a blank screen is never longer than two presses.
 */
let asked = null;

/**
 * Says on the element of the tiles whether a page is shown or used, so that Escape elsewhere goes to whatever is open on
 * top. The spine calls this whenever the state of the pages may have changed.
 */
export function layered(pages) {
  if (hands.page == null) asked = null;
  if (!pages.host?.dataset) return;
  if (pages.revealed || hands.page != null) pages.host.dataset.layer = LAYER;
  else delete pages.host.dataset.layer;
}

/** Whether something is open above the pages, which Escape closes first. */
const above = where => [...where.document.querySelectorAll('[data-layer]')].some(open => Number(open.dataset.layer) > LAYER);

/**
 * Escape, unless something above the pages is open. With the hands it lets go and does nothing else; otherwise, and when
 * the hands were asked to let go already, it covers every page here, before anything travels. Returns whether it acted,
 * and then the key goes no further.
 */
export function escape(pages, event, where = globalThis) {
  if (event.key !== 'Escape' || above(where)) return false;
  const using = hands.page;
  if (using == null && !pages.revealed) return false;
  if (using != null && asked !== using) {
    asked = using;
    hands.leave(pages);
  } else {
    asked = null;
    pages.cover();
  }
  event.preventDefault();
  event.stopImmediatePropagation();
  return true;
}

/** Called once, before the canvas listens for keys itself, so that a page is covered before a tool is left. */
export function startCover(pages, where = globalThis) {
  where.addEventListener?.('keydown', event => escape(pages, event, where), true);
}

/**
 * Words about pages that were said in this window and that the server passed on: `{ type: 'page-word', word, page }`
 * with `word` one of `hands`, `done`, `back`, `reload`. They do what a movement in this window would, and no more: the
 * server lets a page be used or sent somewhere only by the window that asks on its own socket.
 */
export function word(pages, message) {
  const { word: said, page } = message ?? {};
  if (said === 'hands' && typeof page === 'string') {
    asked = null;
    hands.take(pages, page);
  } else if (said === 'done') {
    // The server has taken the hands away already, whoever had them. This lets go here without waiting to hear of it.
    hands.leave(pages);
  } else if (said === 'back' || said === 'reload') {
    // The words were heard here, but the page is used in another window, and that one was not asked.
    if (hands.page == null) pages.notice?.('Another window uses the page.', 7000);
    else hands.travel(pages, said);
  }
}
