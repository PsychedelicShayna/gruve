// Draws scenes and animates from one to the next. It knows shapes, never what they mean, so every module looks and
// moves alike without any code here.
import { color, css } from './palette.js';
import { picture } from './images.js';

const FONTS = { body: 'Figtree, system-ui, sans-serif', hand: '"Patrick Hand", cursive' };
const MOVE = 520, ENTER = 480, LEAVE = 240, STAGGER = 55, GLOW = 2600, RISE = 160;

export const still = matchMedia('(prefers-reduced-motion: reduce)');
const clamp = (v, a, b) => Math.min(b, Math.max(a, v));
export const lerp = (a, b, t) => a + (b - a) * t;
const lerpAll = (a, b, t) => a.map((v, i) => lerp(v, b[i], t));
const glide = t => 1 - (1 - t) ** 4;
const overshoot = t => 1 + 2.2 * (t - 1) ** 3 + 1.2 * (t - 1) ** 2;

/** A shape between two shapes, or null when one has to fade into the other. Colours become numbers on the way. */
function between(a, b, t) {
  if (!a || a.shape !== b.shape) return null;
  const paint = key => (a[key] && b[key] ? lerpAll(rgba(a[key]), rgba(b[key]), t) : b[key]);
  if (b.shape === 'rect') {
    if (!a.fill !== !b.fill || !a.stroke !== !b.stroke) return null;
    return { ...b, rect: lerpAll(a.rect, b.rect, t), r: lerp(a.r, b.r, t), fill: paint('fill'), stroke: paint('stroke') };
  }
  if (b.shape === 'curve') {
    if (a.dashed !== b.dashed) return null;
    return { ...b, points: course(a.points, b.points, t), width: lerp(a.width, b.width, t), stroke: paint('stroke') };
  }
  if (b.shape === 'area') return { ...b, points: course(a.points, b.points, t), base: lerp(a.base, b.base, t), fill: paint('fill') };
  if (b.shape === 'blob') return a.outlines.length === b.outlines.length ? { ...b, outlines: b.outlines.map((o, i) => course(a.outlines[i], o, t)), fill: paint('fill') } : null;
  if (b.shape === 'arc') {
    const [inner, outer, from, sweep] = lerpAll([a.inner, a.outer, a.from, a.sweep], [b.inner, b.outer, b.from, b.sweep], t);
    return { ...b, inner, outer, from, sweep, fill: paint('fill') };
  }
  if (b.shape === 'solid') {
    if (a.form !== b.form || a.axis !== b.axis) return null;
    return { ...b, center: lerpAll(a.center, b.center, t), size: lerpAll(a.size, b.size, t), detail: lerp(a.detail, b.detail, t), fill: paint('fill') };
  }
  if (b.shape === 'tube') return a.closed === b.closed ? { ...b, points: course(a.points, b.points, t), thick: lerp(a.thick, b.thick, t), fill: paint('fill') } : null;
  if (b.shape === 'image') return a.asset === b.asset && a.fit === b.fit ? { ...b, rect: lerpAll(a.rect, b.rect, t), r: lerp(a.r, b.r, t) } : null;
  if (b.shape === 'text') {
    if (a.lines.join('\n') !== b.lines.join('\n') || a.weight !== b.weight || a.align !== b.align) return null;
    return { ...b, at: lerpAll(a.at, b.at, t), size: lerp(a.size, b.size, t), fill: paint('fill') };
  }
  return null;
}

/** Curves with more segments grow out of the end of those with fewer. */
function course(a, b, t) {
  const point = (points, i) => points[Math.min(i, points.length - 1)];
  return Array.from({ length: Math.max(a.length, b.length) }, (_, i) => lerpAll(point(a, i), point(b, i), t));
}

/** A shape on its way out of the node's origin, along one axis. Text moves but is never squeezed. */
function grown(shape, t, axis) {
  const on = point => point.map((v, i) => (i === axis ? v * t : v));
  if (shape.shape === 'rect') {
    const [x, y, w, h] = shape.rect;
    return { ...shape, rect: axis ? [x, y * t, w, h * t] : [x * t, y, w * t, h] };
  }
  return shape.at ? { ...shape, at: on(shape.at) } : shape;
}

export const rgba = paint => (typeof paint === 'string' ? color(paint) : paint);

/** The first part of a chain of cubic curves, up to `t` of its length in segments. */
function partOf(points, t) {
  const segments = (points.length - 1) / 3;
  const whole = Math.min(segments - 1, Math.floor(t * segments)), rest = t * segments - whole;
  const kept = points.slice(0, whole * 3 + 1);
  const [a, b, c, d] = points.slice(whole * 3, whole * 3 + 4);
  const ab = lerpAll(a, b, rest), bc = lerpAll(b, c, rest), cd = lerpAll(c, d, rest);
  const abc = lerpAll(ab, bc, rest), bcd = lerpAll(bc, cd, rest);
  return [...kept, ab, abc, lerpAll(abc, bcd, rest)];
}

/** One node on its way from where it was to where it belongs. */
class Actor {
  constructor(node, start, still) {
    this.node = node;
    this.from = null;
    this.start = start;
    this.length = still ? 0 : ENTER;
    this.leaving = false;
  }

  /** Aims for a new version of the node, from wherever it is right now. */
  become(node, now, still) {
    const unchanged = !this.leaving && JSON.stringify(node) === JSON.stringify(this.node);
    if (unchanged) return;
    this.from = this.pose(now);
    this.node = node;
    this.start = now;
    this.length = still ? 0 : MOVE;
    this.leaving = false;
  }

  leave(now, still) {
    if (this.leaving) return;
    this.from = this.pose(now);
    this.start = now;
    this.length = still ? 0 : LEAVE;
    this.leaving = true;
  }

  done(now) {
    return now >= this.start + this.length;
  }

  pose(now) {
    const { node, from } = this;
    const t = this.length ? clamp((now - this.start) / this.length, 0, 1) : now >= this.start ? 1 : 0;
    if (this.leaving) return { ...from, alpha: from.alpha * (1 - t), scale: from.scale * lerp(1, 0.94, t) };
    if (from) {
      const e = glide(t);
      const shapes = [];
      node.shapes.forEach((shape, i) => {
        const old = from.shapes[i];
        const mixed = t < 1 ? between(old?.shape, shape, e) : shape;
        if (mixed) return shapes.push({ shape: mixed, alpha: lerp(old && t < 1 ? old.alpha : 1, 1, e) });
        if (old) shapes.push({ shape: old.shape, alpha: old.alpha * (1 - e) });
        shapes.push({ shape, alpha: e });
      });
      if (t < 1) for (const old of from.shapes.slice(node.shapes.length)) shapes.push({ shape: old.shape, alpha: old.alpha * (1 - e) });
      return { at: lerpAll(from.at, node.at, e), spot: node.spot && lerpAll(from.spot, node.spot, e), alpha: lerp(from.alpha, 1, e), scale: lerp(from.scale, 1, e), drawn: lerp(from.drawn, 1, e), shapes };
    }
    const axis = { reach: 0, rise: 1 }[node.enter];
    const shapes = node.shapes.map(shape => ({ shape: axis === undefined || t === 1 ? shape : grown(shape, glide(t), axis), alpha: 1 }));
    const pop = node.enter === 'pop';
    return { at: node.at, spot: node.spot, alpha: clamp(t * 2.5, 0, 1), scale: pop ? lerp(0.8, 1, overshoot(t)) : 1, drawn: node.enter === 'draw' ? glide(t) : 1, shapes };
  }
}

/** One surface in its frame on the screen, with its own camera. */
export class View {
  constructor(id) {
    this.id = id;
    this.actors = new Map();
    this.camera = null;        // { x, y, zoom }: the point in the middle of the frame, and pixels per unit
    this.aim = null;
    this.frame = null;         // [x, y, w, h] on the screen
    this.frameAim = null;
    this.farthest = 0.05;      // the smallest zoom by hand: far enough to see what fit() shows
    this.free = false;         // the person moved the camera, so it stays where they put it
    this.bounds = [0, 0, 0, 0];
    this.floor = 0;            // how much of the frame's bottom belongs to the conversation
    this.names = {};           // what a person would call each thing
    this.lit = new Map();      // when a node was last mentioned, by its key
    this.pointed = new Set();  // keys of the nodes the person points at
  }

  /** Gives back what it holds outside of the page's own memory. */
  close() {}

  update(scene, now, live) {
    const seen = new Set();
    let arrivals = 0;
    for (const node of scene.nodes) {
      seen.add(node.key);
      const actor = this.actors.get(node.key);
      if (actor) actor.become(node, now, live || still.matches);
      else this.actors.set(node.key, new Actor(node, still.matches ? now : now + Math.min(arrivals++ * STAGGER, 900), still.matches));
    }
    for (const [key, actor] of this.actors) if (!seen.has(key)) actor.leave(now, still.matches);
    // The scene's order is the drawing order; what is leaving goes underneath.
    const order = new Map(scene.nodes.map((node, i) => [node.key, i]));
    this.actors = new Map([...this.actors].sort(([a], [b]) => (order.get(a) ?? -1) - (order.get(b) ?? -1)));
    this.bounds = scene.bounds;
    this.dots = scene.dots;
    if (!this.free && !live) this.fit();
  }

  place(frame, floor) {
    // This runs after every message. During a drag the camera has to stay, or the thing slides away under the pointer.
    const same = this.aim && this.floor === floor && frame.every((v, i) => v === this.frameAim[i]);
    this.floor = floor;
    this.frameAim = frame;
    this.frame ??= frame;
    if (!this.free && !same) this.fit();
  }

  /** Brings everything into view. */
  fit() {
    this.free = false;
    if (!this.frameAim) return;
    const [, , w, h] = this.frameAim, [x, y, bw, bh] = this.bounds;
    // Room for the title and some air, but never most of a small frame.
    const air = Math.min(1, w / 300, h / 400), [top, side, bottom] = [84 * air, 44 * air, this.floor * air];
    const zoom = clamp(Math.min((w - 2 * side) / Math.max(bw, 1), (h - top - bottom) / Math.max(bh, 1)), 0.00001, 1.3);
    this.farthest = Math.min(0.05, zoom);
    this.aim = { x: x + bw / 2, y: y + bh / 2 + (bottom - top) / 2 / zoom, zoom };
    this.camera ??= { ...this.aim };
  }

  pan(dx, dy) {
    this.free = true;
    const { zoom } = this.camera;
    this.aim = { ...this.camera, x: this.camera.x - dx / zoom, y: this.camera.y - dy / zoom };
    this.camera = { ...this.aim };
  }

  zoom(factor, sx, sy) {
    this.free = true;
    const [x, y] = this.toSurface(sx, sy, this.aim);
    const zoom = clamp(this.aim.zoom * factor, this.farthest, 6);
    const [fx, fy, fw, fh] = this.frame;
    this.aim = { zoom, x: x - (sx - fx - fw / 2) / zoom, y: y - (sy - fy - fh / 2) / zoom };
  }

  toSurface(sx, sy, camera = this.camera) {
    const [fx, fy, fw, fh] = this.frame;
    return [(sx - fx - fw / 2) / camera.zoom + camera.x, (sy - fy - fh / 2) / camera.zoom + camera.y];
  }

  /** What a node stands for, or nothing if it is gone: a thing, or a part of one. */
  meaning(key) {
    const actor = this.actors.get(key);
    return actor && !actor.leaving && { id: actor.node.thing, part: actor.node.part };
  }

  /** Everything that can be talked about. A thing with parts, such as a series, is only its parts. */
  things() {
    const nodes = [...this.actors.values()].filter(({ node, leaving }) => node.thing && !leaving).map(actor => actor.node);
    // Without a name it can only be meant by its number.
    return nodes.map(({ key, n, thing, part }) => {
      const name = part ?? (Object.hasOwn(this.names, thing) ? this.names[thing] : undefined);
      return { surface: this.id, key, n, name, id: part === undefined && name !== undefined ? thing : '' };
    });
  }

  light(key) {
    // What is lit already goes on from how bright it is.
    const now = performance.now(), glow = this.lit.has(key) ? this.glow(key, now) : 0;
    this.lit.set(key, now - glow * RISE);
  }

  /** How brightly a node is lit: it comes on quickly and fades slowly. */
  glow(key, now) {
    const since = now - this.lit.get(key);
    if (!(since < GLOW)) { this.lit.delete(key); return 0; }
    return Math.min(1, since / RISE) * (1 - Math.max(0, since - 900) / (GLOW - 900)) ** 2;
  }

  /** Points at a thing, or at a part of one. */
  pointAt(id, part) {
    for (const [key, { node, leaving }] of this.actors) if (!leaving && node.thing === id && (node.part ?? null) === (part ?? null)) this.pointed.add(key);
  }

  /**
   * The thing under a point on the screen: the topmost, except that a line is easier to hit than what lies around it, and
   * something small shows through the empty middle of something bigger. Points of a line share the space where their
   * targets overlap.
   */
  hit(sx, sy) {
    const [x, y] = this.toSurface(sx, sy);
    let found = null, away = 0;
    const now = performance.now();
    for (const actor of this.actors.values()) {
      const { node, leaving } = actor;
      // What has not begun to appear cannot be meant.
      if (now < actor.start && !actor.from) continue;
      // Where it is painted, which is not yet where it belongs while it glides.
      const pose = actor.done(now) ? null : actor.pose(now), at = pose?.at ?? node.at;
      const shapes = pose ? pose.shapes.map(item => soFar(item.shape, pose.drawn)) : node.shapes;
      const [ax, ay, w, h] = pose ? areaNow(node, shapes) : node.area;
      const [dx, dy] = [x - at[0] - ax, y - at[1] - ay];
      if (leaving || !node.thing) continue;
      if (node.traced) {
        const touch = touched(shapes, node.area, x - at[0], y - at[1], REACH / this.camera.zoom);
        if (!touch) continue;
        // What is filled hides everything below it. Of lines, the nearest is meant.
        if (!touch.solid && found) {
          if (touch.line !== undefined) {
            if (found.line <= touch.line) continue;
          } else if (touch.hole || found.line !== undefined || found.area[2] * found.area[3] <= w * h) continue;
        }
        [found, away] = [{ ...node, at, line: touch.line }, 0];
        continue;
      }
      if (!((dx >= 0 && dy >= 0 && dx <= w && dy <= h) || shapes.some(s => onArc(s, x - at[0], y - at[1])))) continue;
      const distance = Math.hypot(dx - w / 2, dy - h / 2);
      const alike = found?.part != null && node.part != null && found.area[2] === node.area[2] && found.area[3] === node.area[3];
      if (alike && distance > away) continue;
      [found, away] = [{ ...node, at }, distance];
    }
    return found;
  }

  /** Draws the surface. Returns whether anything is still moving. */
  draw(ctx, now, elapsed, look) {
    const ease = still.matches ? 1 : 1 - Math.exp(-elapsed / 110);
    let moving = false;
    const follow = (value, aim, slack) => {
      if (Math.abs(aim - value) < slack || ease === 1) return aim;
      moving = true;
      return lerp(value, aim, ease);
    };
    this.frame = this.frame.map((v, i) => follow(v, this.frameAim[i], 0.4));
    const { camera, aim } = this;
    camera.zoom = follow(camera.zoom, aim.zoom, aim.zoom * 0.0008);
    camera.x = follow(camera.x, aim.x, 0.25 / aim.zoom);
    camera.y = follow(camera.y, aim.y, 0.25 / aim.zoom);

    const [fx, fy, fw, fh] = this.frame;
    ctx.save();
    ctx.beginPath();
    ctx.rect(fx, fy, fw, fh);
    ctx.clip();
    if (this.dots) this.drawDots(ctx);
    ctx.translate(fx + fw / 2, fy + fh / 2);
    ctx.scale(camera.zoom, camera.zoom);
    ctx.translate(-camera.x, -camera.y);
    const corner = this.toSurface(fx, fy), margin = 80;
    const seen = [corner[0] - margin, corner[1] - margin, corner[0] + fw / camera.zoom + margin, corner[1] + fh / camera.zoom + margin];
    for (const [key, actor] of this.actors) {
      const ended = actor.done(now);
      if (ended && actor.leaving) { this.actors.delete(key); continue; }
      if (!ended) moving = true;
      if (now < actor.start && !actor.from) continue;
      const pose = actor.pose(now);
      const glow = this.lit.has(key) ? this.glow(key, now) : 0;
      if (this.lit.has(key)) moving = true;
      if (ended && !inSight(actor.node, seen)) continue;
      if (glow) drawGlow(ctx, actor.node, pose, glow, look.pixels * camera.zoom);
      drawPose(ctx, pose, look.pixels * camera.zoom);
    }
    for (const { node, leaving } of this.actors.values()) if (!leaving && this.pointed.has(node.key)) drawRing(ctx, node, camera.zoom);
    if (look.numbers > 0.01) {
      for (const { node, leaving } of this.actors.values()) if (node.n && !leaving) drawNumber(ctx, node, look.numbers, camera.zoom);
    }
    ctx.restore();
    return moving;
  }

  drawDots(ctx) {
    const [fx, fy, fw, fh] = this.frame;
    let step = 32 * this.camera.zoom;
    while (step < 22) step *= 2;
    const [ox, oy] = [fx + fw / 2 - this.camera.x * this.camera.zoom, fy + fh / 2 - this.camera.y * this.camera.zoom];
    ctx.fillStyle = css(color('ink/9'));
    ctx.beginPath();
    for (let x = fx + ((((ox - fx) % step) + step) % step); x < fx + fw; x += step) {
      for (let y = fy + ((((oy - fy) % step) + step) % step); y < fy + fh; y += step) ctx.rect(x - 0.8, y - 0.8, 1.6, 1.6);
    }
    ctx.fill();
  }
}

/** Strokes are part of what a node covers, and a link reaches further than the area that reacts to a pointer. */
function inSight(node, [left, top, right, bottom]) {
  const [ax, ay, w, h] = node.area, [x, y] = node.at;
  const box = [x + ax, y + ay, x + ax + w, y + ay + h];
  for (const shape of node.shapes) {
    const round = shape.outer ? [[-shape.outer, -shape.outer], [shape.outer, shape.outer]] : [];
    for (const [px, py] of shape.points || round) {
      box[0] = Math.min(box[0], x + px); box[1] = Math.min(box[1], y + py);
      box[2] = Math.max(box[2], x + px); box[3] = Math.max(box[3], y + py);
    }
  }
  return box[2] > left && box[0] < right && box[3] > top && box[1] < bottom;
}

function drawPose(ctx, { at, alpha, scale, drawn, shapes }, pixels) {
  if (alpha <= 0) return;
  ctx.save();
  ctx.translate(...at);
  ctx.scale(scale, scale);
  for (const item of shapes) {
    ctx.globalAlpha = alpha * item.alpha;
    DRAW[item.shape.shape](ctx, item.shape, drawn, pixels);
  }
  ctx.restore();
}

/** Light behind a node, in its shape and colour. */
function drawGlow(ctx, { area: [x, y, w, h] }, pose, glow, pixels) {
  const paints = pose.shapes.flatMap(({ shape }) => [shape.stroke, shape.fill]).filter(paint => paint && !(typeof paint === 'string' && paint.startsWith('canvas')));
  // What is tiny, or has no shape of its own such as one value of a line, is a small light where it is.
  // A long line is not tiny, however thin it is.
  if ((w * h < 1600 && Math.max(w, h) < 80) || !pose.shapes.length) {
    const r = Math.max(Math.min(w, h) / 3, 5);
    pose = { ...pose, alpha: pose.alpha * glow * 0.6, shapes: [{ shape: { shape: 'rect', rect: [x + w / 2 - r, y + h / 2 - r, r * 2, r * 2], r, fill: paints[0] || 'ink' }, alpha: 1 }] };
  }
  // What lies on a filled shape would only blur it. Lines and letters shine together.
  const [{ shape: first }] = pose.shapes, paint = paints[0] || 'ink';
  const lit = first.fill && first.shape !== 'text' ? pose.shapes.slice(0, 1) : pose.shapes;
  const own = rgba(paint).slice(0, 3), light = color('canvas')[0] > 128, grey = Math.max(...own) - Math.min(...own) < 32;
  // On a light canvas grey light would be a smudge, so what has no colour shines like a lamp.
  const hue = light ? (grey ? color('amber').slice(0, 3) : own) : own.map(v => lerp(v, 255, 0.25));
  ctx.save();
  ctx.shadowColor = css([...hue, 0.95 * glow]);
  ctx.shadowBlur = 46 * pixels;
  // Once is a hint, twice is a light.
  const shapes = lit.map(({ shape, alpha }) => ({ shape: { ...shape, lift: false, halo: null }, alpha }));
  for (let i = 0; i < 2; i++) drawPose(ctx, { ...pose, shapes }, pixels);
  ctx.restore();
}

export const DRAW = {
  rect(ctx, { rect: [x, y, w, h], r, fill, stroke, width, lift }, _drawn, pixels) {
    ctx.beginPath();
    ctx.roundRect(x, y, w, h, Math.max(0, Math.min(r, w / 2, h / 2)));
    if (fill) {
      if (lift) {
        // Shadows ignore the camera, so they are scaled by hand.
        ctx.shadowColor = 'rgba(8,4,16,.28)';
        ctx.shadowBlur = 26 * pixels;
        ctx.shadowOffsetY = 9 * pixels;
      }
      ctx.fillStyle = css(rgba(fill));
      ctx.fill();
      ctx.shadowColor = 'transparent';
    }
    if (stroke) {
      ctx.strokeStyle = css(rgba(stroke));
      ctx.lineWidth = width;
      ctx.stroke();
    }
  },

  curve(ctx, { points, stroke, width, dashed, heads }, drawn) {
    const part = drawn < 1 ? partOf(points, Math.max(drawn, 0.001)) : points;
    ctx.strokeStyle = ctx.fillStyle = css(rgba(stroke));
    ctx.lineWidth = width;
    ctx.lineCap = ctx.lineJoin = 'round';
    ctx.setLineDash(dashed ? [width * 3, width * 3.2] : []);
    ctx.beginPath();
    ctx.moveTo(...part[0]);
    for (let i = 1; i < part.length; i += 3) ctx.bezierCurveTo(...part[i], ...part[i + 1], ...part[i + 2]);
    ctx.stroke();
    ctx.setLineDash([]);
    if (heads[1]) arrow(ctx, part.at(-1), part.at(-2), width);
    if (heads[0]) arrow(ctx, part[0], part[1], width);
  },

  area(ctx, { points, base, fill }, drawn) {
    const part = drawn < 1 ? partOf(points, Math.max(drawn, 0.001)) : points;
    const far = part.reduce((far, [, y]) => (Math.abs(y - base) > Math.abs(far - base) ? y : far), base);
    const [r, g, b, a] = rgba(fill), fade = ctx.createLinearGradient(0, far, 0, base);
    fade.addColorStop(0, css([r, g, b, a * 0.42]));
    fade.addColorStop(1, css([r, g, b, a * 0.04]));
    ctx.fillStyle = fade;
    ctx.beginPath();
    ctx.moveTo(part[0][0], base);
    ctx.lineTo(...part[0]);
    for (let i = 1; i < part.length; i += 3) ctx.bezierCurveTo(...part[i], ...part[i + 1], ...part[i + 2]);
    ctx.lineTo(part.at(-1)[0], base);
    ctx.fill();
  },

  blob(ctx, { outlines, fill }, drawn) {
    ctx.beginPath();
    for (const points of outlines) {
      ctx.moveTo(...points[0]);
      for (let i = 1; i < points.length; i += 3) ctx.bezierCurveTo(...points[i], ...points[i + 1], ...points[i + 2]);
    }
    ctx.globalAlpha *= drawn;
    ctx.fillStyle = css(rgba(fill));
    ctx.fill('evenodd');
  },

  arc(ctx, { inner, outer, from, sweep, fill }, drawn) {
    const end = from + sweep * drawn;
    if (end - from < 0.0005) return;
    ctx.beginPath();
    ctx.arc(0, 0, outer, from, end);
    ctx.arc(0, 0, inner, end, from, true);
    ctx.closePath();
    ctx.fillStyle = css(rgba(fill));
    ctx.fill();
    // A seam in the colour of the canvas keeps neighbours apart. It is thinner on a small ring, such as one in an
    // embed, where a thin slice would vanish under it.
    ctx.strokeStyle = css(color('canvas'));
    ctx.lineWidth = sweep < 6.28 ? Math.min(4, outer / 40) : 0.01;
    ctx.lineJoin = 'round';
    ctx.stroke();
  },

  /** A picture in its rectangle. Until it has come, and if it never does, a quiet place keeps its room. */
  image(ctx, { asset, rect: [x, y, w, h], r, fit }) {
    const image = picture(asset);
    ctx.save();
    ctx.beginPath();
    ctx.roundRect(x, y, w, h, Math.max(0, Math.min(r, w / 2, h / 2)));
    if (image) {
      ctx.clip();
      const [wide, high] = [image.naturalWidth || w, image.naturalHeight || h];
      const scale = (fit === 'cover' ? Math.max : Math.min)(w / wide, h / high);
      ctx.imageSmoothingQuality = 'high';
      ctx.drawImage(image, x + (w - wide * scale) / 2, y + (h - high * scale) / 2, wide * scale, high * scale);
    } else {
      ctx.fillStyle = css(color('ink/6'));
      ctx.fill();
      if (image === false) {
        // It is gone for good: a frame with a stroke through it says that something is missing here.
        ctx.strokeStyle = css(color('ink/28'));
        ctx.lineWidth = 1.5;
        ctx.setLineDash([6, 6]);
        ctx.stroke();
        ctx.setLineDash([]);
        ctx.beginPath();
        const d = Math.min(w, h, 56) / 4;
        ctx.moveTo(x + w / 2 - d, y + h / 2 + d);
        ctx.lineTo(x + w / 2 + d, y + h / 2 - d);
        ctx.stroke();
      }
    }
    ctx.restore();
  },

  text(ctx, { at: [x, y], lines, size, leading, weight, font, fill, align, halo }) {
    ctx.font = `${weight} ${size}px ${FONTS[font]}`;
    ctx.textAlign = align;
    ctx.textBaseline = 'alphabetic';
    lines.forEach((line, i) => {
      const base = y + (i + 0.5) * size * leading + size * 0.35;
      if (halo) {
        ctx.strokeStyle = css(rgba(halo));
        ctx.lineWidth = size * 0.55;
        ctx.lineJoin = 'round';
        ctx.strokeText(line, x, base);
      }
      ctx.fillStyle = css(rgba(fill));
      ctx.fillText(line, x, base);
    });
  },
};

/** How far from a line a click still means it, in pixels. */
export const REACH = 9;

/**
 * Whether a point is on a line of a node, and how near, or on something filled, or in the empty middle of an outline. The
 * empty middle of something filled is a hole.
 */
function touched(shapes, [ax, ay, w, h], x, y, reach) {
  let line = Infinity, solid = false, inside = false, filled = false;
  for (const { shape, points, width, outlines } of shapes) {
    if (shape === 'curve') {
      const flat = chain(points, x, y, reach + width / 2);
      if (!flat) continue;
      for (let i = 1; i < flat.length; i++) line = Math.min(line, Math.max(0, toLine(x, y, flat[i - 1], flat[i]) - width / 2));
      // A hand does not quite meet the point where it began.
      if (Math.hypot(flat[0][0] - flat.at(-1)[0], flat[0][1] - flat.at(-1)[1]) < 5) inside ||= crossings(flat, x, y) % 2 === 1;
    } else if (shape === 'blob') {
      filled = true;
      solid ||= outlines.reduce((sum, points) => sum + crossings(chain(points, x, y, 0) || [], x, y), 0) % 2 === 1;
    } else if (shape === 'text') {
      inside ||= x >= ax && y >= ay && x <= ax + w && y <= ay + h;
    }
  }
  if (line <= reach) return { line, solid };
  return solid || inside ? { solid, hole: filled && !solid } : null;
}

/** A curve as short straight lines, or nothing if it stays away from a point. */
function chain(points, x, y, reach) {
  let [left, top, right, bottom] = [Infinity, Infinity, -Infinity, -Infinity];
  for (const [px, py] of points) {
    left = Math.min(left, px); right = Math.max(right, px);
    top = Math.min(top, py); bottom = Math.max(bottom, py);
  }
  if (x < left - reach || x > right + reach || y < top - reach || y > bottom + reach) return null;
  const flat = [points[0]];
  for (let i = 1; i < points.length; i += 3) {
    const [a, b, c, d] = [points[i - 1], points[i], points[i + 1], points[i + 2]];
    // As many as it takes to stay within a quarter of a unit of the curve, which depends on how much it bends.
    const bend = Math.max(Math.hypot(a[0] - 2 * b[0] + c[0], a[1] - 2 * b[1] + c[1]), Math.hypot(b[0] - 2 * c[0] + d[0], b[1] - 2 * c[1] + d[1]));
    const steps = clamp(Math.ceil(Math.sqrt(3 * bend)), 1, 200);
    for (let step = 1; step <= steps; step++) {
      const t = step / steps, u = 1 - t;
      flat.push([0, 1].map(k => u * u * u * a[k] + 3 * u * u * t * b[k] + 3 * u * t * t * c[k] + t * t * t * d[k]));
    }
  }
  return flat;
}

function toLine(x, y, [ax, ay], [bx, by]) {
  const [dx, dy] = [bx - ax, by - ay], long = dx * dx + dy * dy;
  const t = long ? clamp(((x - ax) * dx + (y - ay) * dy) / long, 0, 1) : 0;
  return Math.hypot(x - ax - t * dx, y - ay - t * dy);
}

/** How often a line from the point to the right crosses an outline. */
function crossings(flat, x, y) {
  let count = 0;
  flat.forEach(([ax, ay], i) => {
    const [bx, by] = flat[(i + 1) % flat.length];
    if (ay > y !== by > y && x < ax + ((y - ay) / (by - ay)) * (bx - ax)) count++;
  });
  return count;
}

/** The part of a shape that is there while it is being drawn. */
function soFar(shape, drawn) {
  if (drawn >= 1) return shape;
  if (shape.shape === 'arc') return { ...shape, sweep: shape.sweep * drawn };
  return shape.shape === 'curve' ? { ...shape, points: partOf(shape.points, Math.max(drawn, 0.001)) } : shape;
}

/** The area of a node whose box is still growing: its edges are as far from the box as they will be in the end. */
function areaNow({ area, shapes: ends }, shapes) {
  const box = all => all.find(({ shape }) => shape === 'rect')?.rect, [now, end] = [box(shapes), box(ends)];
  return now && end ? area.map((v, i) => v + now[i] - end[i]) : area;
}

function onArc({ shape, inner, outer, from, sweep }, x, y) {
  if (shape !== 'arc') return false;
  const away = Math.hypot(x, y), turn = (((Math.atan2(y, x) - from) % (2 * Math.PI)) + 2 * Math.PI) % (2 * Math.PI);
  return away >= inner && away <= outer && turn <= sweep;
}

function arrow(ctx, [x, y], [bx, by], width) {
  const angle = Math.atan2(y - by, x - bx), long = 5 + width * 2.6;
  ctx.beginPath();
  for (const side of [-1, 1]) {
    ctx.moveTo(x, y);
    ctx.lineTo(x - long * Math.cos(angle + side * 0.5), y - long * Math.sin(angle + side * 0.5));
  }
  ctx.stroke();
}

/** Marks what the person points at. */
function drawRing(ctx, node, zoom) {
  const [x, y, w, h] = node.area, gap = 7 / zoom;
  ctx.beginPath();
  ctx.roundRect(node.at[0] + x - gap, node.at[1] + y - gap, w + 2 * gap, h + 2 * gap, 18);
  ctx.strokeStyle = css(color('ink'));
  ctx.lineWidth = 2.5 / zoom;
  ctx.stroke();
}

/** The number a person says to mean this thing. It keeps its size on the screen at any zoom. */
export function drawNumber(ctx, node, alpha, zoom) {
  // A link has no corner to sit on, so its number is smaller and rests just above the middle. Neither have bare words, and
  // it would cover how they begin, so it follows them.
  const { shapes, area: [ax, ay, broad, tall] } = node;
  const words = shapes.every(({ shape }) => shape === 'curve' || shape === 'text')
    && shapes.some(({ shape, at, align }) => shape === 'text' && align !== 'center' && at[0] - ax < 1);
  const link = shapes[0]?.shape === 'curve', small = link || words;
  ctx.save();
  ctx.font = `700 ${small ? 12 : 15}px ${FONTS.body}`;
  const text = String(node.n), high = small ? 19 : 26, wide = Math.max(high, ctx.measureText(text).width + high * 0.55);
  const [x, y] = words ? [ax + broad + (wide / 2 + 5) / zoom, ay + tall / 2] : link ? [0, ay - 5 / zoom] : [ax + 4, ay + 2];
  ctx.translate(node.at[0] + x, node.at[1] + y);
  ctx.scale(1 / zoom, 1 / zoom);
  ctx.globalAlpha = alpha;
  ctx.beginPath();
  ctx.roundRect(-wide / 2, -high / 2, wide, high, high / 2);
  ctx.fillStyle = css(color(small ? 'canvas' : 'ink'));
  ctx.fill();
  if (small) {
    ctx.strokeStyle = css(color('ink/50'));
    ctx.lineWidth = 1.2;
    ctx.stroke();
  }
  ctx.fillStyle = css(color(small ? 'ink' : 'canvas'));
  ctx.textAlign = 'center';
  ctx.textBaseline = 'alphabetic';
  ctx.fillText(text, 0, small ? 4.2 : 5.3);
  ctx.restore();
}
