// What this page shows of each surface, told to the server once the camera has come to rest.
//
// The words, which the server shares (src/viewport.rs): a `frame` is the rectangle of a surface that is on the screen, in
// surface units and without what the conversation covers. `zoom` is screen pixels per surface unit, and `size` is the
// same rectangle in pixels.

const round = (value, digits = 1) => Math.round(value * 10 ** digits) / 10 ** digits;

/** What a view shows as it is drawn right now, or nothing as long as that cannot be said. */
export function report(view) {
  const { camera, frame, floor = 0 } = view;
  if (!camera || !frame) return null;
  // A low frame keeps half of itself for the picture, so the conversation can cover more than the floor it was given.
  // One pixel stays, so that a frame it covers whole still says that nothing is in sight.
  const [fx, fy, fw, fh] = frame, under = Math.min(Math.max(floor, view.covered ?? 0), fh - 1);
  const size = { w: Math.round(fw), h: Math.round(fh - under) };
  if (!(size.w > 0 && size.h > 0)) return null;
  if (camera.target) {
    // A scene that turns by itself never rests, and from where it is seen means nothing. Saying only that it is there
    // takes back what was said of it before. `turning` stays set after a scene was told to stop or a person held it by
    // zooming, so it counts only as long as the scene would still turn it.
    if (view.turning && !view.free && (view.space?.turn ?? true)) return { type: 'viewport', surface: view.id, size };
    const { target, yaw, pitch, far } = camera;
    if (![...target, yaw, pitch, far].every(Number.isFinite)) return null;
    const seen = { target: target.map(v => round(v, 3)), yaw: round(yaw, 3), pitch: round(pitch, 3), far: round(far, 3), moved: Boolean(view.free) };
    return { type: 'viewport', surface: view.id, size, camera: seen };
  }
  const [x, y] = view.toSurface(fx, fy), { zoom } = camera;
  if (![x, y, zoom].every(Number.isFinite) || !(zoom > 0)) return null;
  const shown = { x: round(x), y: round(y), w: round(size.w / zoom), h: round(size.h / zoom) };
  // In a small frame the fit can put things behind the conversation, so it has to be looked at: a pixel
  // of slack, and everything painted has to be inside what is not covered.
  const [bx, by, bw, bh] = view.bounds ?? [x, y, 0, 0], slack = 1 / zoom + 0.1;
  const holds = bx >= shown.x - slack && by >= shown.y - slack && bx + bw <= shown.x + shown.w + slack && by + bh <= shown.y + shown.h + slack;
  return {
    type: 'viewport',
    surface: view.id,
    frame: shown,
    zoom: round(zoom, 4),
    size,
    // Left alone, a view keeps everything in sight by itself, also what is painted later.
    fitted: !view.free && holds,
  };
}

/** Watches the views as they are drawn, and sends what each shows when it has stayed the same for a moment. */
export class Reporter {
  /** `send` returns whether the report went out. */
  constructor(send, { rest = 250, later = (run, after) => setTimeout(run, after), never = timer => clearTimeout(timer) } = {}) {
    Object.assign(this, { send, rest, later, never });
    this.now = new Map();    // what each view in sight shows, as text, by its surface
    this.sent = new Map();   // what the server knows
    this.timer = null;
  }

  /** After every drawing, with the views in sight. This sends nothing itself, so a camera on its way is never told. */
  seen(views) {
    const now = new Map();
    for (const view of views) {
      const shows = report(view);
      if (shows) now.set(view.id, JSON.stringify(shows));
    }
    const moved = now.size !== this.now.size || [...now].some(([id, text]) => this.now.get(id) !== text);
    this.now = now;
    const owed = [...now].some(([id, text]) => this.sent.get(id) !== text);
    if (!moved && (!owed || this.timer !== null)) return;
    if (this.timer !== null) this.never(this.timer);
    this.timer = owed ? this.later(() => this.tell(), this.rest) : null;
  }

  tell() {
    this.timer = null;
    for (const [id, text] of this.now) {
      if (this.sent.get(id) !== text && this.send(JSON.parse(text))) this.sent.set(id, text);
    }
  }

  /**
   * The server knows nothing any more, as after a new connection or when another canvas was opened. The next drawing
   * tells it again. A report that waited for its moment of rest is dropped with the rest: it was of what was drawn
   * before, and sent now it would be taken for the canvas that came.
   */
  forget() {
    this.sent.clear();
    this.now = new Map();
    if (this.timer !== null) this.never(this.timer);
    this.timer = null;
  }
}
