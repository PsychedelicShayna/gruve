// Part cover (browser lane): hiding the pages in this window, and the words about them.
//
// A page is covered here first and on the server afterwards: the pictures leave the screen before anything travels. Every
// picture carries the cover generation it was taken under, and a picture of an older generation is never drawn.
//
// skeleton: what is here is enough for one tile that can be revealed and covered. The part makes it complete: the two
// steps of Escape with the hands, a lost connection, a reconnect, and the words.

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

/** What the server says of a page, with what this window covered since: an older state does not uncover it again. */
export function merged(before, told) {
  const least = before?.least ?? 0;
  return { ...told, least, covered: told.covered || told.generation < least };
}

/**
 * Says on the element of the tiles whether a page is revealed, so that Escape elsewhere goes to whatever is open on top.
 * The spine calls this whenever the state of the pages may have changed.
 */
export function layered(pages) {
  if (!pages.host?.dataset) return;
  if (pages.revealed) pages.host.dataset.layer = LAYER;
  else delete pages.host.dataset.layer;
}

/** Whether something is open above the pages, which Escape closes first. */
const above = where => [...where.document.querySelectorAll('[data-layer]')].some(open => Number(open.dataset.layer) > LAYER);

/**
 * Escape covers every page, unless something above is open. It does nothing else then. skeleton: one step; with the
 * hands, the first Escape only lets them go.
 */
export function escape(pages, event, where = globalThis) {
  if (event.key !== 'Escape' || !pages.revealed || above(where)) return false;
  pages.cover();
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
 * with `word` one of `hands`, `done`, `back`, `reload`. skeleton: nothing yet.
 */
export function word(_pages, _message) {}
