// The laser pointer: a tool that draws bright strokes over the canvas to show something. A stroke is no part of the
// canvas. It is sent once, when it is finished, so that the assistant is told what it did along with the next words,
// and it fades: bright at first, then an ember for as long as the assistant has not heard of it. What still glows is
// what the assistant is going to be told.
//
// Every drag has another colour, so that "the green one" and "the pink one" can be told apart in speech.
import { color, css } from './palette.js';
import { THRESHOLD } from './tools.js';

/** The colours of the strokes, in the order they are given. The server knows how a person calls each. */
export const COLOURS = ['leaf', 'rose', 'amber', 'sky', 'coral', 'violet'];
/** How long a stroke is bright, how long it takes to cool down to an ember, and how long an ember takes to go out. */
export const BRIGHT = 4000, COOL = 1500, OUT = 400;
/** How long strokes wait for words after the last one was drawn. The server forgets them after as long. */
export const WAIT = 60000;
/** How many points of a stroke are sent. A rough shape needs no more. */
export const MOST = 64;

/** At most `most` of these points, evenly, with the first and the last. */
export function thin(points, most = MOST) {
  if (points.length <= most) return points;
  return Array.from({ length: most }, (_, i) => points[Math.round(i * (points.length - 1) / (most - 1))]);
}

/**
 * How a stroke looks at a moment: `{ width, alpha, halo }`, or nothing once it is gone. `newest` is when the last
 * stroke was drawn, and `still` leaves out everything that moves.
 */
export function glow({ born, gone }, clock, newest = born, still = false) {
  const ember = { width: 2, alpha: 0.5, halo: 0 };
  const cool = Math.min(1, Math.max(0, (clock - born - BRIGHT) / COOL));
  const t = still ? Math.round(cool) : cool;
  const lit = { width: 4 - 2 * t, alpha: 1 - 0.5 * t, halo: 0.22 * (1 - t) };
  // Nobody is told of what waited too long, so it does not glow either.
  const end = Math.min(gone ?? Infinity, newest + WAIT);
  if (clock < end) return t < 1 ? lit : ember;
  const out = still ? 1 : (clock - end) / OUT;
  return out < 1 ? { width: lit.width, alpha: lit.alpha * (1 - out), halo: lit.halo * (1 - out) } : null;
}

/** Whether a view is flat, with a camera that has a zoom. A scene in space is seen from somewhere instead. */
const flat = view => typeof view?.camera?.zoom === 'number';

export class Laser {
  constructor() {
    this.strokes = [];     // { id, surface, color, points, flat, born, gone }, the oldest first
    this.held = null;      // the stroke that is being drawn
    this.next = 0;         // which colour the next drag gets
    this.latest = null;    // the outline of the stroke that was drawn last, in any window
    this.timer = null;
  }

  /**
   * `tools` is the seam for pointer tools, `send(message)` tells the server, `say(text, ms)` shows a short note,
   * `wake()` asks for a new picture, `cursor(name, on)` shows what the pointer does, and `view(id)` finds the view of a
   * surface. `hold(on)` keeps dictated words from being sent while a stroke is drawn, and `still()` tells whether
   * nothing should move. The rest is for tests: `now()` is the clock, `later` waits.
   */
  start({ tools, send, say = () => {}, wake = () => {}, cursor = () => {}, hold = () => {}, view, now = () => performance.now(), still = () => false, later = (run, after) => setTimeout(run, after) }) {
    Object.assign(this, { tools, send, say, wake, cursor, hold, view, now, still, later });
    tools.register('laser', this.tool());
    globalThis.addEventListener?.('keydown', event => this.key(event));
    return this;
  }

  /** Alt+P turns the pointer on and off. */
  key(event) {
    if (!event.altKey || event.code !== 'KeyP' || event.repeat) return false;
    event.preventDefault();
    this.toggle();
    return true;
  }

  get on() { return this.tools.active === 'laser'; }

  /** Turns the pointer on or off. Returns whether it is on now. */
  turn(on) {
    if (on) return this.tools.activate('laser');
    if (this.on) this.tools.activate();
    return false;
  }

  toggle() { return this.turn(!this.on); }

  /** For the dock: a round button that shows whether the pointer is on. `glyph` is the inside of a 24 by 24 drawing. */
  get button() {
    return {
      id: 'laser',
      label: 'Laser pointer',
      glyph: '<path d="M4 20 14.5 9.5"/><path d="M17 3v3M17 11v1M12 7h2M20 7h1M14 4l1 1M20 10l-1-1M20 4l-1 1"/>',
      run: () => this.toggle(),
      state: () => ({ on: this.on, label: this.on ? 'Put the laser pointer away' : 'Laser pointer' }),
    };
  }

  /** The outline of the stroke that was drawn last: `{ surface, bounds: { x, y, w, h }, closed, color, id }`, in surface units. */
  last() { return this.latest; }

  tool() {
    return {
      enter: () => { this.cursor('laser', true); this.say('Laser pointer. Esc leaves.', 2000); },
      leave: () => this.cursor('laser', false),
      down: ({ view, screen, world, node, button }, gesture) => {
        if (button !== 0) return;
        const level = flat(view);
        this.held = gesture.data = { view, flat: level, color: this.pick(), points: [this.place(view, screen, world)], at: screen, met: [] };
        if (!level && node?.thing) this.held.met.push(node.thing);
        // Words that were dictated just before wait for the stroke they are about, however long it takes.
        this.hold(true);
        this.wake();
      },
      move: ({ screen, world, node }, { data }) => {
        if (!data.view) return;
        // A scene in space has no place for a point, so what the line meets on the screen is kept instead.
        if (!data.flat && node?.thing && data.met.at(-1) !== node.thing) data.met.push(node.thing);
        if (Math.hypot(screen[0] - data.at[0], screen[1] - data.at[1]) < 2) return;
        data.points.push(this.place(data.view, screen, world));
        data.at = screen;
        this.wake();
      },
      up: (point, { data, moved, start }) => {
        if (!data.view) return;
        this.held = null;
        const far = (a, b) => Math.hypot(a[0] - b[0], a[1] - b[1]);
        // A quick hand is released past the last place it was seen at, or without having been seen on its way at all.
        // Where it was released is where the stroke ends.
        const dragged = moved || Boolean(point?.screen && far(point.screen, start.screen) >= THRESHOLD);
        if (dragged && point?.screen && far(point.screen, data.at) >= 2) {
          if (!data.flat && point.node?.thing && data.met.at(-1) !== point.node.thing) data.met.push(point.node.thing);
          data.points.push(this.place(data.view, point.screen, point.world));
        }
        try { this.finish(data, dragged); } finally { this.hold(false); }
      },
      // A stroke that was cut short was not meant.
      cancel: (point, { data }) => {
        this.held = null;
        if (data.view) this.hold(false);
        this.wake();
      },
    };
  }

  /** Where a point of a stroke is kept: on the surface, or for a scene in space in the pixels of its frame. */
  place(view, screen, world) {
    return flat(view) ? world : [screen[0] - view.frame[0], screen[1] - view.frame[1]];
  }

  /** The next colour in turn that no stroke has which still waits. */
  pick() {
    const waiting = this.strokes.filter(stroke => stroke.gone == null).map(stroke => stroke.color);
    const free = COLOURS.findIndex((_, i) => !waiting.includes(COLOURS[(this.next + i) % COLOURS.length]));
    const at = (this.next + Math.max(free, 0)) % COLOURS.length;
    this.next = (at + 1) % COLOURS.length;
    return COLOURS[at];
  }

  finish({ view, flat: level, color: name, points, met }, dragged) {
    const now = this.now(), round = v => Math.round(v * 10) / 10;
    const stroke = { id: Math.random().toString(36).slice(2, 12), surface: view.id, color: name, points: dragged ? points : points.slice(0, 1), flat: level, born: now, gone: null };
    const message = { type: 'laser', id: stroke.id, surface: stroke.surface, color: name, points: thin(stroke.points).map(point => point.map(round)) };
    Object.assign(message, level ? { zoom: view.camera.zoom } : { over: met });
    // Without the server nobody is going to hear of it, so it does not wait.
    if (!this.send(message)) stroke.gone = now + BRIGHT;
    this.strokes.push(stroke);
    this.wake();
  }

  /** The server tells of a stroke, of this window or another, or that strokes are over. */
  hear({ stroke, reads, bounds, closed, again, gone, wiped }) {
    const now = this.now();
    if (stroke) {
      const known = this.strokes.find(other => other.id === stroke.id);
      if (bounds && !again) {
        const [x, y, w, h] = bounds;
        this.latest = { surface: stroke.surface, bounds: { x, y, w, h }, closed: Boolean(closed), color: stroke.color, id: stroke.id };
      } else if (!again) this.latest = null;
      // The assistant missed what it was told, so the stroke waits again.
      if (known && again) known.gone = null;
      // How it was read, so that a loop that went wrong is seen before anything is said.
      else if (known) this.say(reads, 2500);
      // A stroke over a scene in space means nothing in a window that sees it from elsewhere.
      else if (stroke.zoom != null) this.strokes.push({ ...stroke, flat: true, born: again ? now - BRIGHT - COOL : now, gone: null });
    }
    for (const stroke of this.strokes) if (gone?.includes(stroke.id)) stroke.gone ??= now;
    if (wiped) this.latest = null;
    this.wake();
  }

  /** Takes back every stroke that still waits. Returns whether there was one. */
  wipe() {
    const now = this.now(), waiting = this.strokes.filter(stroke => glow(stroke, now, this.newest()) && stroke.gone == null);
    if (!waiting.length) return false;
    for (const stroke of waiting) stroke.gone = now;
    this.send({ type: 'laser', wipe: true });
    this.wake();
    return waiting.length > 0;
  }

  /** Another canvas was opened: what was drawn on the one before is gone with it, also what was still fading. */
  forget() {
    this.strokes = [];
    this.held = null;
    this.latest = null;
    this.wake();
  }

  newest() { return Math.max(...this.strokes.map(stroke => stroke.born)); }

  /** Paints the strokes over the picture, in screen pixels. Returns whether something is changing right now. */
  draw(ctx, clock) {
    const still = this.still(), newest = this.newest();
    let moving = false, next = Infinity;
    this.strokes = this.strokes.filter(stroke => glow(stroke, clock, newest, still));
    for (const stroke of this.strokes) {
      const end = Math.min(stroke.gone ?? Infinity, newest + WAIT), cooling = clock >= stroke.born + BRIGHT && clock < stroke.born + BRIGHT + COOL;
      if (!still && (clock >= end || cooling)) moving = true;
      // Otherwise it stays as it is until it cools or goes out, and the picture can rest until then.
      // Without motion it becomes an ember in one step, halfway through the time it would have cooled in.
      else next = Math.min(next, clock < stroke.born + BRIGHT + (still ? COOL / 2 : 0) ? stroke.born + BRIGHT + (still ? COOL / 2 : 0) : Infinity, end);
      this.paint(ctx, stroke, glow(stroke, clock, newest, still));
    }
    if (this.held) this.paint(ctx, { ...this.held, surface: this.held.view.id }, { width: 4, alpha: 1, halo: 0.22 });
    clearTimeout(this.timer);
    if (!moving && next < Infinity) this.timer = this.later(() => this.wake(), Math.max(0, next - clock) + 20);
    return moving;
  }

  paint(ctx, { surface, color: name, points, flat: level }, { width, alpha, halo }) {
    const view = this.view(surface);
    // The same name can come back as another kind of surface, where the points mean something else.
    if (!view?.frame || flat(view) !== level) return;
    const [fx, fy, fw, fh] = view.frame, { camera } = view;
    const at = level
      ? points.map(([x, y]) => [(x - camera.x) * camera.zoom + fx + fw / 2, (y - camera.y) * camera.zoom + fy + fh / 2])
      : points.map(([x, y]) => [fx + x, fy + y]);
    // `name-ink` is the shade that can be seen on a light canvas.
    const [r, g, b] = color(`${name}-ink`);
    ctx.save();
    ctx.beginPath();
    ctx.rect(fx, fy, fw, fh);
    ctx.clip();
    ctx.lineCap = ctx.lineJoin = 'round';
    ctx.beginPath();
    if (at.length === 1) {
      // A click is a point: a small ring around it.
      ctx.arc(at[0][0], at[0][1], 10, 0, 2 * Math.PI);
    } else {
      ctx.moveTo(...at[0]);
      for (let i = 1; i < at.length - 1; i++) ctx.quadraticCurveTo(...at[i], (at[i][0] + at[i + 1][0]) / 2, (at[i][1] + at[i + 1][1]) / 2);
      ctx.lineTo(...at.at(-1));
    }
    for (const [wide, opacity] of [[width * 3, alpha * halo], [width, alpha]]) {
      if (opacity <= 0) continue;
      ctx.strokeStyle = css([r, g, b, opacity]);
      ctx.lineWidth = wide;
      ctx.stroke();
    }
    ctx.restore();
  }
}

/** The laser pointer of the page. `app.js` gives it the tools and the connection. */
export const laser = new Laser();
