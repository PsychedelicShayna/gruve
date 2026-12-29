// The menu on a thing: a right click shows what can be done with it. It is one menu for the whole page. Whoever has
// something to offer adds it with `contextMenu.add`, and the menu numbers the rows as they come.
//
// It opens with its first row under the pointer, so that a right click and a left click, without moving, do the first
// thing. At the bottom of the window, where that row cannot be there, no row is. A number chooses as well. Escape or a click elsewhere closes it, and any other key closes it and goes on to
// the words. It never takes the focus from them.

/** Where it is among the things that lie over the canvas: with Home and the pickers, which it does not share the page with. */
export const LAYER = 20;
const WIDTH = 248, HEAD = 34, ROW = 48, EDGE = 12, PAD = 8;

const STYLE = `
#menu { position: fixed; z-index: 6; box-sizing: border-box; width: ${WIDTH}px; padding: ${PAD}px; border-radius: 14px; background: var(--panel); box-shadow: 0 10px 40px #0005; opacity: 0; transition: opacity .12s; }
#menu.on { opacity: 1; }
#menu header { height: ${HEAD}px; padding: 0 12px; overflow: hidden; color: var(--soft); font: 500 14px/${HEAD}px Figtree, sans-serif; text-overflow: ellipsis; white-space: nowrap; }
#menu button { display: flex; align-items: center; gap: 12px; width: 100%; height: ${ROW}px; padding: 0 12px; border: 0; border-radius: 10px; background: none; color: var(--ink); font: 500 17px Figtree, sans-serif; text-align: left; cursor: pointer; }
#menu button:hover { background: color-mix(in srgb, var(--ink) 9%, transparent); }
#menu kbd { display: grid; place-items: center; flex: none; width: 24px; height: 24px; border-radius: 12px; background: var(--ink); color: var(--canvas); font: 700 13px Figtree, sans-serif; }
`;

const offers = [];
let box = null, rows = [], watch = null;

/**
 * What every offer has for this point, as { head, items }: `head` says what the menu is about, and comes from the
 * first offer that names one. An offer returns { head, items: [{ label, act }] }, or nothing if it has nothing here.
 */
export function gather(point, from = offers) {
  const all = from.map(offer => offer(point)).filter(found => found?.items?.length);
  return { head: all.find(found => found.head)?.head ?? '', items: all.flatMap(found => found.items) };
}

/**
 * The corner of a menu of `count` rows for a pointer at [x, y] in a window of [width, height]: the middle of its first
 * row is under the pointer, unless that would leave the window.
 */
export function place([x, y], count, [width, height], headed = true) {
  const tall = 2 * PAD + (headed ? HEAD : 0) + count * ROW;
  const within = (at, size, room) => Math.round(Math.max(EDGE, Math.min(at, room - size - EDGE)));
  const top = y - PAD - (headed ? HEAD : 0) - ROW / 2;
  // With no room below, it lies above the pointer: moved up only, a later row would be under it, and a click without
  // moving would do that instead of the first thing.
  return [within(x - 44, WIDTH, width), within(top + tall + EDGE > height ? y - tall - 4 : top, tall, height)];
}

/** The row that a key chooses, or nothing. Only from the empty field of the words, where a number cannot be a word. */
export function chosenBy(event, count, composer) {
  const free = composer && globalThis.document?.activeElement === composer && composer.value === '';
  if (!free || event.ctrlKey || event.metaKey || event.altKey || event.isComposing || !/^[1-9]$/.test(event.key)) return null;
  const row = Number(event.key) - 1;
  return row < count ? row : null;
}

const above = () => [...document.querySelectorAll('[data-layer]')].some(other => other !== box && Number(other.dataset.layer) > LAYER);

function open(point) {
  close();
  const { head, items } = gather(point);
  // Something that lies over the canvas comes first, such as the line that says a picture is ready. No menu opens
  // then, and the browser's own stays away as well, wherever this one would have been.
  if (above()) return items.length > 0;
  if (!items.length) return false;
  if (!document.getElementById('menu-style')) document.head.append(Object.assign(document.createElement('style'), { id: 'menu-style', textContent: STYLE }));
  const make = (tag, text, more = {}) => Object.assign(document.createElement(tag), { textContent: text, ...more });
  const shown = box = make('div', '', { id: 'menu' });
  box.setAttribute('role', 'menu');
  if (head) box.setAttribute('aria-label', head);
  box.dataset.layer = LAYER;
  if (head) box.append(make('header', head));
  rows = items.map(({ label, act }, i) => {
    const button = make('button', '', { type: 'button', tabIndex: -1 });
    button.setAttribute('role', 'menuitem');
    button.append(make('kbd', String(i + 1)), make('span', label));
    button.addEventListener('click', () => { close(); act(); });
    box.append(button);
    return act;
  });
  // The words keep the focus, as they do when the canvas is clicked.
  box.addEventListener('mousedown', event => event.preventDefault());
  box.addEventListener('contextmenu', event => event.preventDefault());
  const [left, top] = place(point.screen, items.length, [innerWidth, innerHeight], Boolean(head));
  Object.assign(box.style, { left: `${left}px`, top: `${top}px` });
  document.body.append(box);
  // Lists of this layer do not share the page, and what lies above comes first: when one opens, this one makes way.
  watch = new MutationObserver(() => { if ([...document.querySelectorAll('[data-layer]')].some(other => other !== shown && Number(other.dataset.layer) >= LAYER)) close(); });
  watch.observe(document.body, { childList: true, subtree: true, attributes: true, attributeFilter: ['data-layer'] });
  requestAnimationFrame(() => shown.classList.add('on'));
  return true;
}

function close() {
  watch?.disconnect();
  box?.remove();
  [box, rows, watch] = [null, [], null];
}

function key(event) {
  if (!box || above() || ['Control', 'Shift', 'Alt', 'Meta'].includes(event.key)) return;
  const row = chosenBy(event, rows.length, document.getElementById('words'));
  // Any other key is for the words, and the menu makes way for them.
  if (row === null && event.key !== 'Escape') return close();
  event.preventDefault();
  event.stopImmediatePropagation();
  const act = row === null ? null : rows[row];
  close();
  act?.();
}

/** A press anywhere else closes the menu and does nothing more, so that it does not point at what lies there. */
function pressed(event) {
  if (!box || box.contains(event.target)) return;
  close();
  // A right click elsewhere opens the menu there.
  if (event.button === 2) return;
  event.preventDefault();
  event.stopImmediatePropagation();
}

export const contextMenu = {
  get open() { return Boolean(box); },

  /**
   * Adds entries: `offer(point)` is asked on a right click, with the point of the tools seam, and returns
   * { head, items: [{ label, act }] } or nothing. Returns a function that takes the offer back.
   */
  add(offer) {
    offers.push(offer);
    return () => { offers.splice(offers.indexOf(offer) >>> 0, 1); };
  },

  /** Puts the menu on the tools seam. */
  start(tools) {
    tools.menu(open);
    addEventListener('keydown', key, true);
    addEventListener('pointerdown', pressed, true);
  },

  close,
};
