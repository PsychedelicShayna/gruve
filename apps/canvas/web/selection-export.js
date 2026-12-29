// A picture of chosen things: one card, a column, or everything that is pointed at, to copy or to save. The things need
// not be in view, because the picture is painted from the scene and not from the window.
//
// The person asks from the menu on a thing, and the assistant with a tool. Either way the server says what belongs in
// the picture (a column brings its tasks, a link comes when both of its ends are there) and orders it from one window
// with `export`, which this answers with `exported`. An order names the canvas and the telling of it that it is for.
// A window that shows another canvas, or the same one after it changed, makes no picture.
import { asTurned, layout, render } from './export.js';
import { contextMenu } from './context-menu.js';

/** Room around the things, in units of the surface. */
export const MARGIN = 24;
/** Pixels for a unit: a single card would be too small to pass on at one. */
export const SCALE = 2;
/** No side of a picture is longer than this. */
export const LONGEST = 4096;
/** How long a picture that could not be copied waits for a key. */
const WAITS = 30000;
/** With the question of what the assistant may do, which comes first if both are there. */
const LAYER = 40;

const STYLE = `
#ready { display: grid; justify-items: center; gap: 2px; margin-bottom: 12px; font-size: 18px; color: var(--ink); opacity: 0; transition: opacity .5s; }
#ready.on { opacity: 1; }
#ready button { min-width: 88px; min-height: 44px; margin: 0 6px; padding: 0 12px; border: 0; background: none; color: var(--soft); font: 500 15px Figtree, sans-serif; cursor: pointer; pointer-events: auto; }
#ready button:hover { color: var(--ink); }
`;

/** What is pointed at on a view, as the ids of things, each one once. A part stands for its whole thing. */
function pointedOn(view) {
  const ids = [...(view?.pointed ?? [])].map(key => view.meaning(key)?.id).filter(id => id !== undefined && id !== null);
  return [...new Set(ids)];
}

/**
 * What a menu at this point is about: { surface, things, label }, or nothing. A thing that is one of several pointed
 * at stands for all of them. Any other thing is meant alone, and what is pointed at stays as it is. On empty canvas it
 * is what is pointed at on that surface.
 */
export function target(point) {
  const { view, node } = point ?? {};
  if (!view) return null;
  const pointed = pointedOn(view), id = node?.thing;
  const things = id === undefined || id === null ? pointed : pointed.length > 1 && pointed.includes(id) ? pointed : [id];
  if (!things.length) return null;
  const name = things.length === 1 && Object.hasOwn(view.names ?? {}, things[0]) ? view.names[things[0]] : '';
  return { surface: view.id, things, label: things.length > 1 ? `${things.length} things` : name || 'This thing' };
}

/**
 * How large the picture of a box of `w` by `h` units is: `SCALE` pixels a unit with `MARGIN` units around it, or less
 * if a side would be longer than `LONGEST`.
 */
export function sizeFor(w, h) {
  const scale = Math.min(SCALE, LONGEST / (Math.max(w, h, 1) + 2 * MARGIN));
  return { scale, padding: Math.round(MARGIN * scale), width: Math.max(1, Math.round((w + 2 * MARGIN) * scale)) };
}

const slug = text => (text ?? '').toLowerCase().replace(/[^\p{L}\p{N}]+/gu, '-').replace(/^-+|-+$/g, '').slice(0, 48).replace(/-+$/, '');

/** The name of the file: the canvas, then the one thing by its name, or how many things there are. */
export function fileName(canvas, names, things) {
  const what = things.length === 1 ? slug(names?.[things[0]]) || 'thing' : `${things.length}-things`;
  return `${slug(canvas) || 'canvas'}-${what}.png`;
}

/**
 * The nodes to paint for these things. An embed is one thing, and what it shows are nodes of their own that belong to
 * no thing: they come along with it.
 */
export function nodeKeys(shown, keys) {
  const embeds = keys.filter(key => Object.hasOwn(shown.embeds ?? {}, key));
  const inside = shown.scene.nodes.filter(node => embeds.some(id => node.key.startsWith(`${id}/`))).map(node => node.key);
  return [...keys, ...inside];
}

let stage = null, held = null, ready = null, framing = null;
// Orders are counted as they come, so that a picture that is late does not take the place of a later one that waits.
let turns = 0;
let on = {
  send: () => false,
  notice: () => {},
  views: () => new Map(),
  paint: render,
  plan: layout,
  copy: blob => navigator.clipboard.write([new ClipboardItem({ [blob.type]: blob })]),
  save(blob, name) {
    const link = Object.assign(document.createElement('a'), { href: URL.createObjectURL(blob), download: name });
    link.click();
    setTimeout(() => URL.revokeObjectURL(link.href), 60000);
  },
};

const counted = things => (things.length === 1 ? 'one thing' : `${things.length} things`);

/** Paints what an order asks for from the canvas as it was told last. Returns { blob, name, width, height, things }. */
async function picture(order) {
  const shown = stage?.shown.find(surface => surface.id === order.surface);
  if (!shown) throw new Error(`The surface ${order.surface} is not shown in this window.`);
  const view = on.views().get(order.surface), scene = asTurned(shown.scene, view);
  const keys = nodeKeys(shown, order.keys);
  let options = { keys };
  // A frame is a flat rectangle. A picture in some other shape than the one asked for would be no answer.
  if (scene.space && order.frame) throw new Error('A scene in space has no flat picture to frame. Ask without a proportion or a margin.');
  // A scene in space has no flat size: its own renderer frames what is left of it.
  if (!scene.space) {
    const [, , w, h] = on.plan(scene, { keys }).crop, { width, padding } = sizeFor(w, h);
    // A frame that was asked for says what the picture shows and how large it is.
    options = order.frame && framing ? framing.options(scene, keys, order.frame) : { keys, width, padding };
  }
  // The name of the canvas as Home has it, and as it is now: painting takes a moment, in which it can change.
  const titled = list => list?.find(surface => surface.title)?.title;
  const canvas = titled(stage.shown) || titled(stage.surfaces);
  const blob = await on.paint(scene, options);
  const { width, height } = scene.space ? { width: 1920, height: 1080 } : on.plan(scene, options);
  for (const node of shown.scene.nodes) if (keys.includes(node.thing ?? node.key)) view?.light?.(node.key);
  on.wake?.();
  return { blob, width, height, doc: order.doc, name: fileName(canvas, shown.names, order.things), things: order.things };
}

/** Whether an order is for the canvas as this window knows it: `true`, `'wait'` for a telling still on its way, or why not. */
function fits(order) {
  if (!stage || stage.doc !== order.doc) return 'This window shows another canvas. Nothing was exported.';
  if (stage.rev < order.rev) return 'wait';
  if (stage.rev > order.rev) return 'The canvas changed before the picture was made. Nothing was exported; ask again.';
  return true;
}

async function make(order) {
  // It names the canvas of the order itself: by the time a copy is through, this window can show another one, and the
  // picture is still of that one.
  const answer = (ok, text) => on.send({ type: 'exported', id: order.id, doc: order.doc, rev: order.rev, ok, text });
  // The person hears why nothing came, too: whoever asked from the menu has no other way to learn it.
  const refuse = text => { on.notice(text, 5000); return answer(false, text); };
  const fit = fits(order);
  if (fit === 'wait') {
    // Only one waits. An older one is for a telling that this one has passed.
    if (held) on.send({ type: 'exported', id: held.id, doc: held.doc, rev: held.rev, ok: false, text: 'Another picture was asked for before this one was made.' });
    held = order;
    return;
  }
  if (fit !== true) return refuse(fit);
  const turn = ++turns;
  try {
    const made = { ...await picture(order), turn };
    // Painting takes a moment, in which another canvas can have been opened. Its window keeps nothing of this one.
    if (stage?.doc !== order.doc) return refuse('Another canvas was opened before the picture was made. Nothing was exported.');
    const size = `${made.width} by ${made.height} pixels`;
    if (order.to !== 'clipboard') {
      on.save(made.blob, made.name);
      on.notice(`Saved ${made.name}`, 2500);
      return answer(true, `Saved ${made.name} to the person's downloads: ${counted(made.things)}, ${size}.`);
    }
    try {
      await on.copy(made.blob);
    } catch {
      if (stage?.doc !== order.doc) return refuse('Another canvas was opened before the picture was copied. Nothing was exported.');
      // A picture that was asked for later already waits: the one line stays about that one.
      if (ready?.turn > turn) return refuse('A picture that was asked for later is waiting. This one was not copied.');
      // A browser lets a page write pictures to the clipboard only while it has the focus. The picture is kept for a key.
      offer(made);
      return answer(true, `The picture is ready (${counted(made.things)}, ${size}), but the browser did not let it onto the clipboard yet. The person sees a line and presses Enter to copy it.`);
    }
    on.notice('Copied as a picture', 2500);
    return answer(true, `Copied a picture to the person's clipboard: ${counted(made.things)}, ${size}.`);
  } catch (error) {
    on.notice(`That could not be exported. ${error.message}`, 7000);
    return answer(false, `That could not be exported. ${error.message}`);
  }
}

// ---------- a picture that could not be copied by itself ----------
const READY = [['copy', 'Copy', 'enter'], ['save', 'Save', 'shift enter'], ['leave', 'Leave it', 'esc']];

function offer(made) {
  // A picture of a canvas that was put away is not offered on the one that is open, and takes nothing from it.
  if (stage?.doc !== made.doc) return;
  leave();
  if (!document.getElementById('ready-style')) document.head.append(Object.assign(document.createElement('style'), { id: 'ready-style', textContent: STYLE }));
  const box = Object.assign(document.createElement('div'), { id: 'ready' });
  box.setAttribute('role', 'status');
  box.setAttribute('data-layer', LAYER);
  const says = Object.assign(document.createElement('div'), { textContent: 'The picture is ready.' }), answers = document.createElement('div');
  for (const [what, label, by] of READY) {
    const button = Object.assign(document.createElement('button'), { type: 'button', tabIndex: -1, textContent: `${label} · ${by}` });
    button.addEventListener('mousedown', event => event.preventDefault());
    button.addEventListener('click', () => selectionExport.settle(what));
    answers.append(button);
  }
  box.append(says, answers);
  // A right click on the line means none of its answers, and the browser's own menu is not asked for either.
  box.addEventListener('contextmenu', event => event.preventDefault());
  document.getElementById('talk').prepend(box);
  ready = { ...made, box, timer: setTimeout(leave, WAITS) };
  requestAnimationFrame(() => box.classList.add('on'));
}

function leave() {
  clearTimeout(ready?.timer);
  ready?.box.remove();
  ready = null;
}

/** Something else that is open on the same layer or above it, such as the question, gets the keys first. */
const outranked = () => [...(globalThis.document?.querySelectorAll?.('[data-layer]') ?? [])].some(other => other !== ready?.box && Number(other.dataset.layer) >= LAYER);

function key(event) {
  const what = selectionExport.key(event);
  if (!what) return;
  event.preventDefault();
  event.stopImmediatePropagation();
  selectionExport.settle(what);
}

export const selectionExport = {
  /**
   * `send(message)` tells the server, `notice(text, duration)` the person. `views()` gives the views by the id of
   * their surface, and `wake()` has the canvas drawn again. `tools` is the tools seam, on which the menu is put. The rest stands in for the browser in tests.
   */
  start({ tools, ...more }) {
    on = { ...on, ...more };
    if (tools) {
      contextMenu.start(tools);
      contextMenu.add(point => selectionExport.items(point));
    }
    globalThis.addEventListener?.('keydown', key, true);
  },

  /** Every message of the server: keeps the canvas as it was told last, and makes the pictures that are ordered. */
  hear(message) {
    if (message.type === 'stage') {
      // Another canvas: a menu and a picture that waits are about the one before, and go with it.
      if (stage && stage.doc !== message.doc) {
        contextMenu.close();
        leave();
      }
      stage = message;
      const waiting = held;
      held = null;
      if (waiting) make(waiting);
    }
    // An order that is to be framed first makes no picture yet: the frame view shows it.
    if (message.type === 'export') return message.to === 'frame' ? framing?.ordered(message) : make(message);
    return undefined;
  },

  /**
   * The frame view takes part: `ordered(order)` gets every order that is to be framed first, and `options(scene, keys,
   * frame)` says what `render` is asked for when an order names a proportion or a margin.
   */
  frames(hook) { framing = hook; },

  /**
   * Saves or copies a picture that was painted elsewhere, `{ blob, name, doc }`, with the notices of a picture that was
   * ordered here. One that the browser does not let onto the clipboard waits for a key in the same line.
   */
  async give(made, to) {
    if (to !== 'clipboard') {
      on.save(made.blob, made.name);
      on.notice(`Saved ${made.name}`, 2500);
      return;
    }
    // Its turn is taken before the copy, like that of an order: a later picture that already waits is not replaced.
    const turn = ++turns;
    try {
      await on.copy(made.blob);
      on.notice('Copied as a picture', 2500);
    } catch {
      if (!(ready?.turn > turn)) offer({ ...made, turn });
    }
  },

  /** What is pointed at, as [{ surface, id }], each thing once. */
  selected() {
    return [...on.views().values()].flatMap(view => pointedOn(view).map(id => ({ surface: view.id, id })));
  },

  /**
   * Asks for a picture of things on one surface, to the `'clipboard'` or to a `'file'`. Without things it is what is
   * pointed at, on the first surface that has any. Returns whether it was asked for.
   */
  take(to, surface, things) {
    if (!things?.length) {
      const all = selectionExport.selected();
      surface = all[0]?.surface;
      things = all.filter(one => one.surface === surface).map(one => one.id);
    }
    if (!things.length) { on.notice('Point at something first.', 2500); return false; }
    if (on.send({ type: 'export', surface, things, to })) return true;
    on.notice('The canvas is not running.', 3000);
    return false;
  },

  /** The rows of a menu for a point of the tools seam: { head, items } or nothing. */
  items(point) {
    const found = target(point);
    if (!found) return null;
    const { surface, things, label } = found;
    return {
      head: label,
      items: [
        { label: 'Copy as a picture', act: () => selectionExport.take('clipboard', surface, things) },
        { label: 'Save as a picture', act: () => selectionExport.take('file', surface, things) },
      ],
    };
  },

  /** Whether a picture waits for a key. */
  get waiting() { return Boolean(ready); },

  /** What this key does with the picture that waits. Enter only from the empty field of the words. */
  key(event, composer = globalThis.document?.getElementById?.('words')) {
    if (!ready || event.isComposing || event.repeat || outranked()) return null;
    if (event.key === 'Escape') return 'leave';
    const empty = composer && document.activeElement === composer && composer.value === '';
    if (event.key !== 'Enter' || !empty) return null;
    return event.shiftKey ? 'save' : 'copy';
  },

  /** Copies or saves the picture that waits, or lets it go. A key or a click is what a browser wants for the clipboard. */
  async settle(what) {
    const made = ready;
    if (!made) return;
    leave();
    if (what === 'save') {
      on.save(made.blob, made.name);
      on.notice(`Saved ${made.name}`, 2500);
    }
    if (what !== 'copy') return;
    try {
      await on.copy(made.blob);
      on.notice('Copied as a picture', 2500);
    } catch {
      // Late, another canvas can be open, or a newer picture can wait: that one stays.
      if (stage?.doc !== made.doc || ready) return;
      on.notice('The browser does not let this page use the clipboard. Save the picture instead.', 7000);
      offer(made);
    }
  },
};
