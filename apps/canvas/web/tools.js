// Pointer tools: what a press, a drag and a release on the canvas mean. One tool is active at a time. This seam keeps
// the pointer, tells a trembling hand from a drag and ends a gesture that was cut short, so a tool only says what it does.
//
// A tool is an object with any of these, each called with a point and, while a pointer is down, the gesture:
//   down(point, gesture)    a pointer went down in a view
//   move(point, gesture)    it moved, after it has gone further than a trembling hand does
//   up(point, gesture)      it was released: `gesture.moved` tells a drag from a click
//   cancel(point, gesture)  the gesture was cut short, by the browser (with a point) or by another tool (without one)
//   hover(point)            a pointer moves that is not down
//   draw(ctx, look)         paints on top of the picture, in screen pixels
//   enter()                 the tool is asked for: returning false refuses
//   leave()                 another tool takes over
//
// A point is { view, node, screen: [x, y], world: [x, y], button, event }: the view under the pointer, what `view.hit`
// finds there, and the place on the screen and on the view's surface. A gesture is { pointer, start, moved, tool, data }:
// `start` is the point where it went down, and `data` belongs to the tool.

/** Where an active tool lies among the things Escape closes, as `data-layer` on the canvas: below every sheet and list. */
export const LAYER = 10;

/** A trembling hand is not a drag. */
export const THRESHOLD = 6;

export class Tools {
  /**
   * `viewAt(x, y)` finds the view under a point on the screen. `capture(id)` and `release(id)` keep a pointer and let
   * it go. `settled()` runs after every gesture has ended, `changed()` after another tool became the active one, and
   * `wake()` asks for a new picture.
   */
  constructor({ viewAt, capture = () => {}, release = () => {}, settled = () => {}, changed = () => {}, wake = () => {} } = {}) {
    Object.assign(this, { viewAt, capture, release, settled, changed, wake });
    this.known = new Map();
    this.first = null;      // the tool that is there when no other was asked for
    this.active = null;     // the name of the tool that gets the next gesture
    this.held = null;       // the gesture of the pointer that is down
    this.menus = [];
  }

  /** Makes a tool known. The first one is the default: it is active until another is asked for, and again after it. */
  register(name, tool) {
    this.known.set(name, tool);
    this.first ??= name;
    this.active ??= name;
    return this;
  }

  /** Makes a tool the active one. Without a name, the default one. Returns whether it is active now. */
  activate(name = this.first) {
    const tool = this.known.get(name);
    if (!tool) return false;
    if (name === this.active) return true;
    if (tool.enter?.() === false) return false;
    this.drop();
    this.known.get(this.active)?.leave?.();
    this.active = name;
    this.changed();
    this.wake();
    return true;
  }

  /** Turns a tool on, or off again if it is the active one. Returns whether it is active now. */
  toggle(name) {
    if (this.active !== name) return this.activate(name);
    this.activate();
    return this.active === name;
  }

  /** Whether another tool than the default one is active. */
  get special() { return this.active !== this.first; }

  /** Whether the pointer that is down has moved far enough to be a drag. */
  get dragging() { return Boolean(this.held?.moved); }

  point(event) {
    const screen = [event.clientX, event.clientY];
    const view = this.viewAt?.(...screen) ?? null;
    return { view, node: view?.hit(...screen) ?? null, screen, world: view ? view.toSurface(...screen) : null, button: event.button, event };
  }

  /** The point of a gesture that goes on: it stays with the view it began in, also outside of it. */
  along(event, held = this.held) {
    const { view } = held.start, screen = [event.clientX, event.clientY];
    return { view, node: view.hit(...screen) ?? null, screen, world: view.toSurface(...screen), button: event.button, event };
  }

  down(event) {
    // The right button opens a menu, which can swallow its release.
    if (this.held || event.button === 2) return;
    const point = this.point(event);
    if (!point.view) return;
    // A pointer that cannot be kept, such as one a script made up, still gets its gesture.
    try { this.capture(event.pointerId); } catch { /* it only ends at the edge of the canvas */ }
    this.held = { pointer: event.pointerId, start: point, moved: false, tool: this.known.get(this.active), data: {} };
    this.held.tool.down?.(point, this.held);
  }

  move(event) {
    const { held } = this;
    if (!held) return this.known.get(this.active)?.hover?.(this.point(event));
    if (event.pointerId !== held.pointer) return;
    const [x, y] = held.start.screen;
    if (!held.moved && Math.hypot(event.clientX - x, event.clientY - y) < THRESHOLD) return;
    held.moved = true;
    held.tool.move?.(this.along(event), held);
  }

  up(event) { this.end(event, 'up'); }

  cancel(event) { this.end(event, 'cancel'); }

  end(event, how) {
    const { held } = this;
    if (event.pointerId !== held?.pointer) return;
    // The gesture is over before the tool hears of it, so a tool may ask for another one from there.
    this.held = null;
    try { held.tool[how]?.(this.along(event, held), held); } finally {
      this.release(held.pointer);
      this.settled();
    }
  }

  /** Ends the gesture that is going on without its release, for a tool that is left in the middle of it. */
  drop() {
    const { held } = this;
    if (!held) return;
    this.held = null;
    try { held.tool.cancel?.(null, held); } finally {
      this.release(held.pointer);
      this.settled();
    }
  }

  draw(ctx, look) { this.known.get(this.active)?.draw?.(ctx, look); }

  /**
   * Offers a menu on a thing: `offer(point)` is asked on a right click and returns whether it opened one. The latest
   * offer is asked first. Returns a function that takes the offer back.
   */
  menu(offer) {
    this.menus.unshift(offer);
    return () => { this.menus = this.menus.filter(other => other !== offer); };
  }

  /** A right click. Returns whether a menu opened, in which case the browser's own must stay away. */
  context(event) {
    const point = this.point(event);
    if (!point.view || !this.menus.some(offer => offer(point))) return false;
    event.preventDefault?.();
    return true;
  }
}

/** The tools of the page. `app.js` gives it the views and the canvas. */
export const tools = new Tools();
