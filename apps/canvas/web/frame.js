// Framing a picture before it is saved: what it holds, which proportion it has and how much room is around it, with the
// picture itself to look at while choosing. What is shown is the very picture that is saved or copied, painted once
// from one description, so there is nothing to compare.
//
// It frames a thing or what is pointed at, what the laser pointer circled last, or a whole surface. A loop can mean the
// things in it or the area it covers, so both are offered and neither is guessed. Nothing is dragged: every choice is a
// large button and a key from the empty field of the words. Where the camera of the window is plays no part.
import { extent, layout, render } from './export.js';
import { contextMenu } from './context-menu.js';
import { LONGEST, SCALE, fileName, nodeKeys, selectionExport, target } from './selection-export.js';

/** Where it is among the things that lie over the canvas: with Home, the menu and the choice of the export. */
export const LAYER = 20;
/** The proportions, as [name, label, width to height]. `as-is` keeps the one that the content has. */
export const PROPORTIONS = [['as-is', 'As it is', null], ['16:9', '16:9', 16 / 9], ['4:3', '4:3', 4 / 3], ['1:1', '1:1', 1], ['3:4', '3:4', 3 / 4]];
/** The margins, as [name, label, share of the larger side of the content]. */
export const MARGINS = [['tight', 'Tight', 0.03], ['balanced', 'Balanced', 0.08], ['roomy', 'Roomy', 0.16]];
/**
 * How far the shadow of something lifted can reach, as the painter draws it: blurred by 26 and 9 further down. The same
 * room is kept on every side, so that the thing itself stays in the middle of its picture and not only its shadow.
 */
const SHADOW = 26 + 9;
/** A loop smaller than this on both sides is a point, and a point is no crop. */
const SMALLEST = 8;
/** How long a C waits for a letter after it: dictation types "can you" a letter every few milliseconds. */
const PAUSE = 160;
/** How often an answer of the server may come too late for a canvas that keeps changing before the person is told. */
const TRIES = 3;
const EMPTY = 'Nothing has its middle inside the loop, so this is its area.';

const named = (list, name, fallback) => list.find(([known]) => known === name) ?? list[fallback];

/**
 * The frame around a box of content, as [x, y, w, h]: first the same margin on all four sides, a `share` of the larger
 * side, then as much more room as the proportion `ratio` (width to height) needs, half of it on either side. It only
 * ever grows, so nothing of the content is cut.
 */
export function frameAround([x, y, w, h], share = 0, ratio = null) {
  const by = share * Math.max(w, h);
  let [fw, fh] = [w + 2 * by, h + 2 * by];
  if (ratio && fw / fh < ratio) fw = fh * ratio;
  else if (ratio) fh = fw / ratio;
  return [x + w / 2 - fw / 2, y + h / 2 - fh / 2, fw, fh];
}

/**
 * The box around everything that the painter draws of these things, as [x, y, w, h] on the surface: the curves of links
 * with their heads, labels, and the shadow of what is lifted. Without keys it is the whole surface.
 */
export function contentOf(scene, keys, measure) {
  const plan = layout(scene, { keys }, measure), [x, y, w, h] = plan.crop;
  const box = [x, y, x + w, y + h];
  for (const node of plan.nodes) {
    if (!node.shapes.some(shape => shape.lift)) continue;
    const e = extent(node, measure);
    if (!e) continue;
    box[0] = Math.min(box[0], e[0] - SHADOW); box[1] = Math.min(box[1], e[1] - SHADOW);
    box[2] = Math.max(box[2], e[2] + SHADOW); box[3] = Math.max(box[3], e[3] + SHADOW);
  }
  return [box[0], box[1], box[2] - box[0], box[3] - box[1]];
}

/**
 * The description of a framed picture, from which both the picture that is shown and the one that is saved are made:
 * `{ keys, crop: [x, y, w, h], width, height, proportion, margin }`. `crop` is the frame on the surface, `width` and
 * `height` are its pixels. With `area` the content is that rectangle exactly and gets no margin; otherwise it is the
 * things of `keys`, or everything.
 */
export function describe(scene, { keys, area, proportion, margin } = {}, measure) {
  if (scene.space) throw new Error('A scene in space has no flat surface to frame.');
  const [how, , ratio] = named(PROPORTIONS, proportion, 0), [room, , share] = named(MARGINS, margin, 1);
  const crop = frameAround(area ?? contentOf(scene, keys, measure), area ? 0 : share, ratio);
  const scale = Math.min(SCALE, LONGEST / Math.max(crop[2], crop[3]));
  const description = { crop, width: Math.max(1, Math.round(crop[2] * scale)), height: Math.max(1, Math.round(crop[3] * scale)), proportion: how, margin: room };
  // An area shows whatever lies in it, so it names no things.
  if (keys && !area) description.keys = keys;
  return description;
}

/** What `render` is asked for to make the picture of a description. The frame is the whole picture, so it has no padding. */
export const optionsFor = ({ keys, crop, width, height }) => ({ ...(keys ? { keys } : {}), crop, width, height, padding: 0 });

/** Whether a point lies in a closed line. */
function within([px, py], line) {
  let odd = false;
  for (let i = 0, j = line.length - 1; i < line.length; j = i++) {
    const [ax, ay] = line[i], [bx, by] = line[j];
    if ((ay > py) !== (by > py) && px < ((bx - ax) * (py - ay)) / (by - ay) + ax) odd = !odd;
  }
  return odd;
}

/**
 * The things whose middle lies in a loop, by their ids in the order of the scene. `points` is the line as it was drawn;
 * without it the rectangle around it counts. A thing that is only a line, such as a link, does not count beside others:
 * it comes along by itself when both of its ends are in the picture. And a thing that the loop was drawn inside of, such
 * as the column of the tasks that were circled, is left out when the loop holds something else.
 */
export function inside(scene, { bounds: { x, y, w, h }, points }, measure) {
  const line = points?.length > 2 ? points : [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
  const found = new Map();
  for (const node of scene.nodes) {
    const e = node.thing === undefined || node.thing === null ? null : extent(node, measure);
    if (!e) continue;
    const had = found.get(node.thing), drawn = node.shapes.some(shape => shape.shape === 'curve') && node.shapes.every(shape => ['curve', 'text'].includes(shape.shape));
    found.set(node.thing, had
      ? { box: [Math.min(had.box[0], e[0]), Math.min(had.box[1], e[1]), Math.max(had.box[2], e[2]), Math.max(had.box[3], e[3])], line: had.line && drawn }
      : { box: e, line: drawn });
  }
  const middle = [...found].filter(([, { box }]) => within([(box[0] + box[2]) / 2, (box[1] + box[3]) / 2], line));
  // A column or a group that reaches round the whole loop is around it, not in it: its middle only happens to be there.
  const held = middle.filter(([, { box }]) => !(box[0] <= x && box[1] <= y && box[2] >= x + w && box[3] >= y + h));
  const hit = held.length ? held : middle;
  const solid = hit.filter(([, thing]) => !thing.line);
  return (solid.length ? solid : hit).map(([id]) => id);
}

/**
 * What a key does in the view, or nothing: `left`, `right`, `up`, `down`, `mode`, `save`, `copy` or `close`. Escape
 * closes from anywhere. Every other key counts only from the empty field of the words, and Tab only when there is a
 * loop to read in two ways.
 */
export function keyAct(event, { free, loop }) {
  if (event.isComposing) return null;
  if (event.key === 'Escape') return 'close';
  if (!free || event.ctrlKey || event.metaKey || event.altKey) return null;
  const act = { ArrowLeft: 'left', ArrowRight: 'right', ArrowUp: 'up', ArrowDown: 'down', Tab: 'mode', Enter: 'save', c: 'copy', C: 'copy' }[event.key];
  if (act === 'mode' && (!loop || event.shiftKey)) return null;
  if ((act === 'save' || act === 'copy') && event.repeat) return null;
  return act ?? null;
}

// ---------- the view ----------
let on = {
  send: () => false,
  notice: () => {},
  laser: null,
  exporter: selectionExport,
  paint: render,
  url: blob => URL.createObjectURL(blob),
  forget: url => URL.revokeObjectURL(url),
};
let stage = null, asked = null, waits = null, view = null, held = null, watch = null;

const shownAs = id => stage?.shown.find(surface => surface.id === id);
const make = (tag, text = '', more = {}) => Object.assign(document.createElement(tag), { textContent: text, ...more });
const above = () => [...document.querySelectorAll('[data-layer]')].some(other => other !== view?.box && Number(other.dataset.layer) > LAYER);

/**
 * The stroke that the laser pointer drew last, as long as it still glows in this window. The pointer remembers its
 * outline for longer, but a stroke that nobody sees any more waits for nothing.
 */
function glowing() {
  const last = on.laser?.last?.(), stroke = last && on.laser.strokes?.find(stroke => stroke.id === last.id && stroke.flat);
  return stroke?.points ? { ...last, points: stroke.points } : null;
}

/** The loop that waits, if the last stroke is one that can frame something on a flat surface in view. */
function circled() {
  const last = glowing();
  if (!last?.closed || !last.bounds || Math.max(last.bounds.w, last.bounds.h) < SMALLEST) return null;
  const shown = shownAs(last.surface);
  if (!shown || shown.scene.space) return null;
  // The line is kept with the view, which outlives the glow.
  return { surface: last.surface, bounds: last.bounds, points: last.points };
}

/** How the picture is made at the moment: what it shows and the two choices. */
function chosen() {
  const { source, mode, proportion, margin } = view, shown = shownAs(source.surface);
  const what = mode === 'area' ? { area: [source.loop.bounds.x, source.loop.bounds.y, source.loop.bounds.w, source.loop.bounds.h] } : { keys: source.keys && nodeKeys(shown, source.keys) };
  return describe(shown.scene, { ...what, proportion, margin });
}

function said({ source, mode }) {
  if (mode === 'area') return 'The area';
  if (!source.things) return 'The whole surface';
  const name = source.things.length === 1 && shownAs(source.surface)?.names?.[source.things[0]];
  return name || (source.things.length === 1 ? 'One thing' : `${source.things.length} things`);
}

/** Saves or copies the picture that is shown, as was asked, and closes the view. */
async function hand(mine) {
  const { want, made, source } = mine, doc = stage.doc;
  const titled = list => list?.find(surface => surface.title)?.title;
  const things = mine.mode === 'area' || !source.things ? null : source.things;
  const name = fileName(titled(stage.shown) || titled(stage.surfaces), things ? shownAs(source.surface)?.names : { frame: mine.mode === 'area' ? 'area' : 'frame' }, things ?? ['frame']);
  close();
  await on.exporter.give({ blob: made.blob, name, doc, width: made.description.width, height: made.description.height, things: things ?? [] }, want === 'copy' ? 'clipboard' : 'file');
}

/**
 * Paints for a view until what it shows is what is chosen: one picture at a time, and after each the newest choice, so
 * that a canvas that keeps changing does not pile pictures up. Only a picture of what is chosen now, of things that the
 * server named for the canvas as it is now, becomes `made`, the one that can be saved.
 */
async function paint(mine) {
  mine.busy = true;
  let made = null;
  try {
    // A view that waits for the server paints nothing: what is chosen stays to be painted when the answer is there.
    while (mine.dirty && !mine.stale && view === mine) {
      mine.dirty = false;
      try {
        const description = chosen();
        made = { description, blob: await on.paint(shownAs(mine.source.surface).scene, optionsFor(description)) };
      } catch (error) {
        made = null;
        if (view !== mine) return null;
        // A picture that failed and is no longer the one chosen, or is of the canvas as it was, is passed over.
        if (mine.dirty || mine.stale) continue;
        close();
        on.notice(`That could not be framed. ${error.message}`, 5000);
        return null;
      }
      const { description } = made;
      if (view !== mine) return made;
      // The canvas changed while this was painted: it is not shown, and the next one waits for the server.
      if (mine.stale) { made = null; mine.dirty = true; continue; }
      if (mine.address) on.forget(mine.address);
      mine.address = on.url(made.blob);
      mine.image.src = mine.address;
      mine.image.alt = `${said(mine)}, framed`;
      mine.says.textContent = `${said(mine)} · ${description.width} by ${description.height} pixels`;
    }
  } finally {
    mine.busy = false;
  }
  if (view !== mine || mine.stale) return made;
  mine.made = made;
  // Save or Copy was pressed while this was on its way.
  if (mine.want) await hand(mine);
  return made;
}

/**
 * Shows what is chosen and has the picture painted for it. A view that waits for the server to say what its things
 * hold now stays waiting whatever is chosen: nothing is painted with what they held before, until `show` has the answer.
 */
function redraw() {
  if (!view) return;
  const mine = view;
  for (const [group, value] of [['mode', mine.mode], ['proportion', mine.proportion], ['margin', mine.margin]]) {
    for (const button of mine.buttons[group]) {
      button.classList.toggle('on', button.dataset.value === value);
      button.setAttribute('aria-pressed', String(button.dataset.value === value));
    }
  }
  // An area is exact, so there is no margin to choose.
  mine.rows.margin.hidden = mine.mode === 'area';
  mine.keys.textContent = ['← → proportion', ...(mine.mode === 'area' ? [] : ['↑ ↓ margin']), ...(mine.rows.mode.hidden ? [] : ['tab things or area'])].join(' · ');
  mine.made = null;
  if (mine.stale) return;
  mine.dirty = true;
  if (!mine.busy) mine.painted = paint(mine);
}

/** What the person asks to frame now is not what Save or Copy was pressed for: that wish ends with the old choice. */
const anew = () => { if (view) view.want = null; };

function show(source) {
  // What is shown now is the newest wish: an answer that is still on its way to an earlier one is for nobody.
  [asked, waits] = [null, null];
  // A canvas that changed under the open view keeps what was chosen.
  const kept = view && view.source.surface === source.surface ? view : null;
  if (!kept) close();
  if (!kept && above()) return false;
  const both = Boolean(source.keys && source.loop);
  const mode = source.keys ? (kept?.mode === 'area' && source.loop ? 'area' : 'things') : source.loop ? 'area' : 'things';
  if (kept) {
    Object.assign(kept, { source, mode, stale: false });
    kept.rows.mode.hidden = !both;
    kept.note.textContent = source.note ?? '';
    redraw();
    return true;
  }
  const box = make('div', '', { id: 'frame' }), image = make('img'), panel = make('section'), says = make('p', '', { className: 'what' });
  box.setAttribute('role', 'dialog');
  box.setAttribute('aria-label', 'Frame a picture');
  box.dataset.layer = LAYER;
  const buttons = {}, rows = {};
  const choice = (group, label, all) => {
    const row = rows[group] = make('div', '', { className: 'choice' });
    row.setAttribute('role', 'group');
    row.setAttribute('aria-label', label);
    buttons[group] = all.map(([value, text]) => {
      const button = make('button', text, { type: 'button', tabIndex: -1 });
      button.dataset.value = value;
      button.addEventListener('click', () => frame.choose(group, value));
      row.append(button);
      return button;
    });
    return row;
  };
  const acts = make('div', '', { className: 'acts' });
  for (const [what, label] of [['save', 'Save · enter'], ['copy', 'Copy · c'], ['close', 'Close · esc']]) {
    const button = make('button', label, { type: 'button', tabIndex: -1, className: what });
    button.addEventListener('click', () => frame.act(what));
    acts.append(button);
  }
  const note = make('p', source.note ?? '', { className: 'note' }), keys = make('p', '', { className: 'keys' });
  panel.append(
    make('h2', 'Frame'), says,
    choice('mode', 'What the loop means', [['things', 'The things inside'], ['area', 'Exactly this area']]), note,
    choice('proportion', 'Proportion', PROPORTIONS), choice('margin', 'Margin', MARGINS),
    acts, keys,
  );
  rows.mode.hidden = !both;
  const figure = make('figure');
  figure.append(image);
  box.append(figure, panel);
  // The words keep the focus, as they do when the canvas is clicked.
  box.addEventListener('mousedown', event => event.preventDefault());
  box.addEventListener('click', event => { if (event.target === box || event.target === figure) close(); });
  view = { box, image, says, note, keys, buttons, rows, source, mode, proportion: 'as-is', margin: 'balanced', painted: null, address: null, made: null, want: null, stale: false, dirty: false, busy: false };
  // Under the words, like Home: what is typed or dictated stays in sight.
  const talk = document.getElementById('talk');
  if (talk?.before) talk.before(box);
  else document.body.append(box);
  // Lists of this layer do not share the page: when one opens, this one makes way. What lies above, a question or the
  // settings, covers it for a while and takes its keys, and what was chosen is still there afterwards.
  if (globalThis.MutationObserver) {
    watch = new MutationObserver(() => { if ([...document.querySelectorAll('[data-layer]')].some(other => other !== box && Number(other.dataset.layer) === LAYER)) close(); });
    watch.observe(document.body, { childList: true, subtree: true, attributes: true, attributeFilter: ['data-layer'] });
  }
  requestAnimationFrame(() => box.classList.add('on'));
  redraw();
  return true;
}

/** Closes the view. An answer of the server that is still on its way is for nobody then. */
function close() {
  clearTimeout(held?.timer);
  watch?.disconnect();
  if (view?.address) on.forget(view.address);
  view?.box.remove();
  [view, held, watch, asked, waits] = [null, null, null, null, null];
}

const same = (a, b) => [...new Set(a)].sort().join('\n') === [...new Set(b)].sort().join('\n');

/**
 * Asks the server what belongs to these things, which then orders the view with `ordered`. `again` is set when the view
 * asks by itself because the canvas changed, which is not the person using this window, and `tries` counts the times an
 * answer came too late for the canvas.
 */
function ask(surface, things, { loop = null, note = '', again = false, tries = 0 } = {}) {
  const shown = shownAs(surface);
  if (!shown) { on.notice('That surface is not in view.', 3000); return false; }
  if (shown.scene.space) { on.notice('A scene in space has no flat picture to frame.', 4000); return false; }
  if (!again) anew();
  asked = { surface, things, loop, note, again, tries, rev: stage.rev };
  if (on.send({ type: 'export', surface, things, to: 'frame', ...(again ? { again } : {}) })) return true;
  asked = null;
  if (!again) on.notice('The canvas is not running.', 3000);
  return false;
}

/**
 * The server says what belongs in the picture of the things that were asked about. Only the answer to what was asked
 * last counts: one for a view that was closed since, or for things that something else was asked about after, is dropped.
 * Returns whether the view shows it now.
 */
function ordered(order) {
  if (!stage || stage.doc !== order.doc || !asked) return false;
  if (asked.surface !== order.surface || !same(asked.things, order.things) || order.rev < asked.rev) return false;
  // The telling of the canvas that it is about is still on its way.
  if (stage.rev < order.rev) { waits = order; return false; }
  const mine = asked;
  asked = null;
  // A loop holds what has its middle in it on the canvas as it is now, which can be other things than were asked about.
  const shown = shownAs(mine.surface), flat = shown && !shown.scene.space;
  const things = mine.loop && flat && stage.rev > mine.rev ? inside(shown.scene, mine.loop) : mine.things;
  if (stage.rev > order.rev || !same(things, mine.things)) {
    if (flat && !things.length) return show({ surface: mine.surface, loop: mine.loop, note: EMPTY });
    // The canvas went on before the answer came. It is asked again a few times, by the view and not by the person
    // using this window, and then the person is told.
    if (mine.tries < TRIES) ask(mine.surface, things, { ...mine, again: true, tries: mine.tries + 1 });
    else if (!view) on.notice('The canvas keeps changing, so nothing was framed. Try again in a moment.', 5000);
    return false;
  }
  return show({ surface: order.surface, things: order.things, keys: order.keys, loop: mine.loop, note: mine.note });
}

function key(event) {
  if (!view || ['Control', 'Shift', 'Alt', 'Meta'].includes(event.key) || above()) return;
  const words = document.getElementById('words'), free = () => Boolean(words) && document.activeElement === words && words.value === '';
  // A C that is followed by another letter at once was the beginning of a word, and goes to the words with it.
  if (held && event.key.length === 1) {
    clearTimeout(held.timer);
    words.value += held.letter;
    words.dispatchEvent(new Event('input', { bubbles: true }));
    held = null;
    return;
  }
  // Any other key takes the place of a C that still waited.
  clearTimeout(held?.timer);
  held = null;
  const act = keyAct(event, { free: free(), loop: !view.rows.mode.hidden });
  // Tab would show the next surface behind the view, which then had nothing to frame. It does nothing here.
  if (!act && event.key !== 'Tab') return;
  event.preventDefault();
  event.stopImmediatePropagation();
  if (!act) return;
  if (act !== 'copy') return void frame.act(act);
  held = { letter: event.key, timer: setTimeout(() => { held = null; if (view && !above() && free()) frame.act('copy'); }, PAUSE) };
}

const step = (list, now, by, round) => {
  const at = list.findIndex(([name]) => name === now) + by;
  return list[round ? (at + list.length) % list.length : Math.max(0, Math.min(list.length - 1, at))][0];
};

export const frame = {
  /**
   * `send(message)` tells the server, `notice(text, duration)` the person, and `laser` is the laser pointer, whose last
   * loop can be framed. `tools` is the tools seam, whose menu gets the entries. The rest stands in for the browser in
   * tests. Returns the row for the settings.
   */
  start({ tools, ...more } = {}) {
    on = { ...on, ...more };
    on.exporter.frames({ ordered, options: (scene, keys, asked) => optionsFor(describe(scene, { keys, ...asked })) });
    if (tools) contextMenu.add(point => frame.items(point));
    globalThis.addEventListener?.('keydown', key, true);
    return frame.row;
  },

  /** Every message of the server: keeps the canvas as it was told last, and the view in step with it. */
  hear(message) {
    if (message.type !== 'stage') return;
    const before = stage;
    stage = message;
    if (before && before.doc !== message.doc) { close(); [asked, waits] = [null, null]; return; }
    const order = waits, was = asked;
    waits = null;
    // An order that waited for this telling shows the view as it is now.
    if (order && ordered(order)) return;
    // A view that could not ask what its things hold asks again when the canvas is told anew, as after a reconnection.
    if (!view || (before?.rev === message.rev && !(view.stale && !asked))) return;
    const { source } = view, shown = shownAs(source.surface);
    if (!shown || shown.scene.space) return close();
    if (!source.things && !source.loop) return redraw();
    // A loop holds what has its middle in it now, and things hold what the server says they hold now. Until it has
    // said so, the picture that is shown is of the canvas as it was, and is not the one to save.
    const things = source.loop ? inside(shown.scene, source.loop) : source.things.filter(id => shown.scene.nodes.some(node => node.thing === id));
    if (!things.length && !source.loop) { close(); on.notice('What was framed is gone.', 3000); return; }
    if (!things.length) { asked = null; return void show({ surface: source.surface, loop: source.loop, note: EMPTY }); }
    view.stale = true;
    view.made = null;
    // The order that waited has asked again already.
    if (asked && asked !== was) return;
    if (ask(source.surface, things, { loop: source.loop, again: true })) return;
    // The server cannot be asked, so nobody knows what the things hold now: the picture stays unsaved until it can.
    on.notice('The canvas changed and cannot be reached, so this picture cannot be saved yet.', 5000);
  },

  get open() { return Boolean(view); },
  /** What is chosen in the open view: `{ mode, proportion, margin }`. */
  get chosen() { return view && { mode: view.mode, proportion: view.proportion, margin: view.margin }; },
  /** The description of the picture in the open view, and the picture, once it is painted. */
  get painted() { return view?.painted ?? null; },
  close,

  /** Frames things of a surface, by id. */
  things(surface, things) { return ask(surface, things); },

  /** Frames what the laser pointer circled last. A stroke that is no loop is no crop: then it is what is pointed at. */
  circled() {
    const loop = circled();
    if (!loop) {
      if (glowing()) on.notice('The last laser stroke is not a closed loop, so it frames nothing.', 4000);
      return frame.pointed();
    }
    const things = inside(shownAs(loop.surface).scene, loop);
    if (things.length) return ask(loop.surface, things, { loop });
    anew();
    return show({ surface: loop.surface, loop, note: EMPTY });
  },

  /** Frames what is pointed at, on the first surface that has any. Returns whether there was something. */
  pointed() {
    const all = on.exporter.selected(), surface = all[0]?.surface;
    return all.length ? ask(surface, all.filter(one => one.surface === surface).map(one => one.id)) : false;
  },

  /** Frames a whole flat surface: this one, or the first one in view that has something. */
  whole(surface) {
    const shown = stage?.shown.find(one => (surface === undefined ? !one.scene.space && one.scene.nodes.length : one.id === surface));
    if (!shown || shown.scene.space || !shown.scene.nodes.length) { on.notice('There is nothing to frame yet.', 3000); return false; }
    anew();
    return show({ surface: shown.id });
  },

  /** Frames what is pointed at, or else the last loop of the laser pointer, or else the whole surface. */
  auto() {
    // What is pointed at and cannot be framed is said to be so, and nothing else is framed in its place.
    if (on.exporter.selected().length) return frame.pointed();
    if (circled()) return frame.circled();
    // A stroke that still waits and is no loop is said to be none, so that nobody wonders why it was passed over.
    const last = glowing();
    const done = frame.whole();
    if (last && done) on.notice('The last laser stroke is not a closed loop, so this is the whole surface.', 4000);
    return done;
  },

  /** The rows of the menu for a point of the tools seam: { head, items } or nothing. */
  items(point) {
    const found = target(point), items = [];
    if (found) items.push({ label: 'Frame…', act: () => frame.things(found.surface, found.things) });
    if (point?.view && circled()) items.push({ label: 'Frame what the laser circled', act: () => frame.circled() });
    return items.length ? { head: found?.label ?? '', items } : null;
  },

  /** The row of the settings' Canvas part. */
  row: { id: 'frame', label: 'Frame', detail: 'Choose what a picture holds, and see it first', order: 250, run: () => frame.auto() },

  /** Chooses in the open view: `group` is `mode`, `proportion` or `margin`. */
  choose(group, value) {
    if (!view || view[group] === value) return;
    if (group === 'mode' && (view.rows.mode.hidden || !['things', 'area'].includes(value))) return;
    if (group === 'proportion' && !PROPORTIONS.some(([name]) => name === value)) return;
    if (group === 'margin' && (!MARGINS.some(([name]) => name === value) || view.mode === 'area')) return;
    view[group] = value;
    redraw();
  },

  /** Does what a key or a button stands for. Saving and copying give the picture that is shown, and close the view. */
  async act(what) {
    if (!view) return;
    if (what === 'close') return close();
    if (what === 'left' || what === 'right') return frame.choose('proportion', step(PROPORTIONS, view.proportion, what === 'left' ? -1 : 1, true));
    if (what === 'up' || what === 'down') return frame.choose('margin', step(MARGINS, view.margin, what === 'up' ? 1 : -1, false));
    if (what === 'mode') return frame.choose('mode', view.mode === 'area' ? 'things' : 'area');
    if (what !== 'save' && what !== 'copy') return;
    // The picture that is shown is the one that goes. While one is still on its way, or the server has yet to say
    // what the things hold on the canvas as it is now, it goes as soon as it is there.
    const mine = view;
    mine.want = what;
    if (mine.made) return hand(mine);
    await mine.painted;
  },
};
