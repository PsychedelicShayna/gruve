// Scenes in three dimensions. A scene here is the same list of nodes as anywhere else; only its shapes are bodies, which
// are lit and turned with WebGL. Labels, numbers and everything about arriving and moving are shared with the painter.
import { color, css } from './palette.js';
import { DRAW, REACH, View, drawNumber, lerp, rgba, still } from './painter.js';

const FOV = 0.62;
/** How far a flat scene can be tipped, in radians: from just below the floor to straight above. */
const TIP = [-0.35, 1.54];

/** Enough directions to look from that nothing leaves the frame between two of them. */
const ROUND = Array.from({ length: 24 }, (_, i) => (i * Math.PI) / 12);

// ---------- vectors ----------
const add = (a, b, k = 1) => [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k];
const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
const unit = a => { const l = Math.hypot(...a) || 1; return [a[0] / l, a[1] / l, a[2] / l]; };

/** Two directions that are square to `d` and to each other. */
function around(d) {
  const u = unit(cross(Math.abs(d[1]) < 0.9 ? [0, 1, 0] : [1, 0, 0], d));
  return [u, cross(d, u)];
}

// ---------- bodies ----------
/** Collects triangles: positions with their normals. */
class Mesh {
  vertices = [];
  triangles = [];

  vertex(p, n) {
    this.vertices.push(...p, ...n);
    return this.vertices.length / 6 - 1;
  }

  /** A grid of points, each `[position, normal]`, that becomes a surface. */
  sheet(rows, columns, at) {
    const first = this.vertices.length / 6;
    for (let i = 0; i <= rows; i++) for (let j = 0; j <= columns; j++) this.vertex(...at(i / rows, j / columns, i, j));
    for (let i = 0; i < rows; i++) {
      for (let j = 0; j < columns; j++) {
        const a = first + i * (columns + 1) + j, b = a + columns + 1;
        this.triangles.push(a, b, a + 1, a + 1, b, b + 1);
      }
    }
  }

  /** Every triangle faces the way its normals point, whichever way round its surface was made. */
  done() {
    const { vertices: v, triangles } = this;
    const point = (i, from = 0) => [v[i * 6 + from], v[i * 6 + from + 1], v[i * 6 + from + 2]];
    for (let i = 0; i < triangles.length; i += 3) {
      const [a, b, c] = triangles.slice(i, i + 3), at = point(a);
      const faces = cross(add(point(b), at, -1), add(point(c), at, -1));
      if (dot(faces, add(add(point(a, 3), point(b, 3)), point(c, 3))) < 0) [triangles[i + 1], triangles[i + 2]] = [c, b];
    }
    const low = [Infinity, Infinity, Infinity], high = [-Infinity, -Infinity, -Infinity];
    for (let i = 0; i < v.length; i++) {
      if (i % 6 > 2) continue;
      low[i % 6] = Math.min(low[i % 6], v[i]);
      high[i % 6] = Math.max(high[i % 6], v[i]);
    }
    const half = low.map((l, i) => (high[i] - l) / 2);
    return { vertices: new Float32Array(v), triangles: new Uint32Array(triangles), low, middle: add(low, half), half, radius: Math.hypot(...half) };
  }
}

/** Puts a body that was made around the y axis on the axis it should point along. */
const turned = (axis, [x, y, z]) => (axis === 0 ? [y, -x, z] : axis === 2 ? [x, -z, y] : [x, y, z]);

function solid({ form, size, axis, detail }) {
  const mesh = new Mesh();
  const half = size.map(s => s / 2);
  if (form === 'ball') {
    mesh.sheet(28, 44, (v, u) => {
      const [t, a] = [v * Math.PI, u * 2 * Math.PI];
      const n = [Math.sin(t) * Math.sin(a), Math.cos(t), Math.sin(t) * Math.cos(a)];
      return [n.map((c, i) => c * half[i]), unit(n.map((c, i) => c / half[i]))];
    });
  } else if (form === 'box') {
    // Slightly round edges catch the light, which is what makes a block look solid.
    const r = Math.min(...half) * 0.16, inner = half.map(h => h - r);
    const steps = [-1, -0.6, -0.25, 0, 0.25, 0.6, 1];
    for (let face = 0; face < 6; face++) {
      const a = face % 3, b = (a + 1) % 3, c = (a + 2) % 3, side = face < 3 ? 1 : -1;
      const grid = [0, 1, 2, 3, 3, 4, 5, 6];
      mesh.sheet(7, 7, (_v, _u, i, j) => {
        const n = [0, 0, 0], corner = [0, 0, 0];
        // Two columns share the middle direction: between them lies the flat part.
        n[a] = side;
        n[b] = side * steps[grid[i]];
        n[c] = steps[grid[j]];
        corner[a] = side * inner[a];
        corner[b] = side * (i < 4 ? -1 : 1) * inner[b];
        corner[c] = (j < 4 ? -1 : 1) * inner[c];
        const normal = unit(n);
        return [add(corner, normal, r), normal];
      });
    }
  } else if (form === 'ring') {
    const wide = Math.max(...size), r = detail / 2, R = wide / 2 - r;
    mesh.sheet(72, 14, (v, u) => {
      const [a, b] = [v * 2 * Math.PI, u * 2 * Math.PI];
      const n = [Math.cos(a) * Math.cos(b), Math.sin(b), Math.sin(a) * Math.cos(b)];
      return [turned(axis, [Math.cos(a) * R + n[0] * r, n[1] * r, Math.sin(a) * R + n[2] * r]), turned(axis, n)];
    });
    const course = Array.from({ length: 49 }, (_, i) => (i * Math.PI) / 24).map(a => turned(axis, [Math.cos(a) * R, 0, Math.sin(a) * R]));
    return { ...mesh.done(), course };
  } else {
    const high = size[axis] / 2, bottom = size[(axis + 1) % 3] / 2 / Math.max(1, detail), top = bottom * detail;
    const r = Math.min(high, Math.max(bottom, top)) * 0.07, slope = Math.atan2(bottom - top, 2 * high);
    // The outline from the middle of the bottom to the middle of the top, as `[radius, height, angle of the normal]`.
    const edge = (radius, y, from, to) => [0, 0.33, 0.67, 1].map(t => {
      const angle = lerp(from, to, t);
      return [Math.max(0, radius - Math.min(r, radius)) + Math.cos(angle) * Math.min(r, radius), y - Math.sign(y) * r + Math.sin(angle) * r, angle];
    });
    const outline = [[0, -high, -Math.PI / 2], ...edge(bottom, -high, -Math.PI / 2, slope), ...edge(top, high, slope, Math.PI / 2), [0, high, Math.PI / 2]];
    mesh.sheet(outline.length - 1, 48, (_v, u, i) => {
      const [radius, y, angle] = outline[i], a = u * 2 * Math.PI;
      const way = [Math.sin(a), 0, Math.cos(a)];
      return [turned(axis, [way[0] * radius, y, way[2] * radius]), turned(axis, [way[0] * Math.cos(angle), Math.sin(angle), way[2] * Math.cos(angle)])];
    });
  }
  return mesh.done();
}

/** Points on a straight line. A rod grows along them. */
const straight = (a, b) => Array.from({ length: 17 }, (_, i) => a.map((v, k) => lerp(v, b[k], i / 16)));

/** A smooth course through the points, close enough together to look round. */
export function smooth(points, closed) {
  if (points.length < 3) return points;
  const at = i => (closed ? points[(i + points.length) % points.length] : points[Math.min(Math.max(i, 0), points.length - 1)]);
  const spans = closed ? points.length : points.length - 1, steps = Math.max(2, Math.min(14, Math.ceil(480 / spans)));
  const course = [];
  for (let i = 0; i < spans; i++) {
    const [a, b, c, d] = [at(i - 1), at(i), at(i + 1), at(i + 2)];
    for (let s = 0; s < steps; s++) {
      const t = s / steps;
      course.push(b.map((_, k) => 0.5 * (2 * b[k] + (c[k] - a[k]) * t + (2 * a[k] - 5 * b[k] + 4 * c[k] - d[k]) * t * t + (3 * b[k] - a[k] - 3 * c[k] + d[k]) * t ** 3)));
    }
  }
  course.push(closed ? course[0] : points.at(-1));
  return course;
}

/** A tube around its first point. */
function tube({ points, thick, closed, heads }) {
  const mesh = new Mesh(), course = smooth(points.map(p => add(p, points[0], -1)), closed), r = thick / 2;
  const total = course.slice(1).reduce((sum, p, i) => sum + Math.hypot(...add(p, course[i], -1)), 0);
  const long = Math.min(thick * 5, total * 0.4), wide = thick * 1.9;
  const way = i => {
    const last = course.length - 1;
    const [a, b] = closed && (i === 0 || i === last) ? [course[last - 1], course[1]] : [course[Math.max(i - 1, 0)], course[Math.min(i + 1, last)]];
    return unit(add(b, a, -1));
  };
  // An arrow's rod ends inside its head.
  let rod = course.map(p => [...p]);
  if (heads[0]) rod[0] = add(rod[0], way(0), long * 0.8);
  if (heads[1]) rod[rod.length - 1] = add(rod.at(-1), way(rod.length - 1), -long * 0.8);
  const single = rod.length === 2;
  if (single) rod = straight(...rod);
  // One with few pieces can afford to be rounder.
  const sides = rod.length > 100 ? 14 : 28;
  // The frame is carried along the course, so that the tube does not twist.
  let d = way(0), [u] = around(d);
  const frames = rod.map((p, i) => {
    // Where the course turns back on itself, it has no direction of its own.
    const next = way(single ? 0 : i);
    if (Math.hypot(...next) > 0.5) d = next;
    const square = add(u, d, -dot(u, d));
    u = Math.hypot(...square) > 1e-6 ? unit(square) : around(d)[0];
    return [p, u, cross(d, u), d];
  });
  const cone = (tip, d) => {
    const [a, b] = around(d), base = add(tip, d, -long);
    mesh.sheet(1, 24, (v, t) => {
      const angle = t * 2 * Math.PI, out = add(a.map(c => c * Math.cos(angle)), b, Math.sin(angle));
      return [add(base, v ? d : out, v ? long : wide), unit(add(out, d, wide / long))];
    });
    mesh.sheet(1, 24, (v, t) => {
      const angle = t * 2 * Math.PI, out = add(a.map(c => c * Math.cos(angle)), b, Math.sin(angle));
      return [add(base, out, v ? wide : 0), d.map(c => -c)];
    });
  };
  const cap = (at, side) => {
    if (closed) return;
    const [p, a, b, d] = frames.at(at);
    mesh.sheet(4, sides, (v, t) => {
      const lift = (v * Math.PI) / 2, angle = t * 2 * Math.PI * side;
      const n = add(add(d.map(c => c * side * Math.cos(lift)), a, Math.sin(lift) * Math.cos(angle)), b, Math.sin(lift) * Math.sin(angle));
      return [add(p, n, r), n];
    });
  };
  if (!heads[0]) cap(0, -1); else cone(course[0], way(0).map(c => -c));
  const before = mesh.triangles.length;
  mesh.sheet(frames.length - 1, sides, (_v, t, i) => {
    const [p, a, b] = frames[i], angle = t * 2 * Math.PI;
    const n = add(a.map(c => c * Math.cos(angle)), b, Math.sin(angle));
    return [add(p, n, r), n];
  });
  const each = (mesh.triangles.length - before) / (frames.length - 1) || 1;
  const outline = rod.map(p => [p, r]);
  [[course[0], way(0)], [course.at(-1), way(course.length - 1).map(c => -c)]].forEach(([tip, back], i) => heads[i] && outline.push([tip, 0], [add(tip, back, long), wide]));
  if (!heads[1]) cap(-1, 1); else cone(course.at(-1), way(course.length - 1));
  // How far the course is drawn after so many corners of triangles, in its points.
  const until = corners => (corners >= mesh.triangles.length ? Infinity : Math.max(0, (corners - before) / each) + 1);
  return { ...mesh.done(), course: [course[0], ...rod, course.at(-1)], outline, until };
}

export const MESHES = { solid, tube };

/** Bodies of the same form and size share a mesh, wherever they are and whatever their colour. */
const keys = new WeakMap();
function meshKey(shape) {
  let key = keys.get(shape);
  if (!key) {
    const { fill, center, points, ...form } = shape;
    keys.set(shape, (key = JSON.stringify([form, points?.map(p => add(p, points[0], -1))])));
  }
  return key;
}

// ---------- WebGL ----------
// Everything is measured from the eye, so that small things keep their form far away from the origin.
const BODY = [`#version 300 es
  layout(location = 0) in vec3 at; layout(location = 1) in vec3 normal;
  uniform mat4 see; uniform vec3 center; uniform float scale, swell;
  out vec3 n, p;
  void main() {
    p = center + at * scale + normal * swell;
    n = normal;
    gl_Position = see * vec4(p, 1);
  }`, `#version 300 es
  precision highp float;
  in vec3 n, p; uniform vec4 paint; uniform vec3 shine; uniform float glow, flat_, light, thin;
  out vec4 result;
  void main() {
    if (flat_ > 0.5) { result = vec4(paint.rgb * paint.a, paint.a); return; }
    vec3 look = normalize(-p), m = normalize(gl_FrontFacing ? n : -n);
    // The light hangs above the viewer's left shoulder and turns with them, so no side is ever in the dark.
    vec3 right = normalize(cross(vec3(0, 1, 0.0001), look));
    vec3 lamp = normalize(look * 0.75 + vec3(0, 1.0, 0) - right * 0.75);
    float key = pow(dot(m, lamp) * 0.5 + 0.5, 1.6), sky = m.y * 0.5 + 0.5;
    vec3 shade = mix(vec3(0.44, 0.39, 0.54), vec3(0.66, 0.6, 0.7), light);
    vec3 lit = paint.rgb * mix(shade, vec3(1.06, 1.03, 0.98), key) * mix(0.86, 1.05, sky);
    float spark = pow(max(dot(m, normalize(lamp + look)), 0.0), 42.0) * 0.2;
    float rim = pow(1.0 - max(dot(m, look), 0.0), 3.0);
    lit += spark + rim * mix(vec3(0.16, 0.14, 0.24), vec3(0.05), light);
    // A thin line has no room for light and shade, only for its colour.
    lit = mix(lit, paint.rgb, thin);
    lit = mix(lit, shine, glow * (0.3 + 0.5 * rim));
    // Glass is clearest where you look straight through it.
    float a = paint.a < 0.99 ? mix(paint.a, min(1.0, paint.a + 0.6), rim) : paint.a;
    result = vec4(lit * a, a);
  }`];

const FLOOR = [`#version 300 es
  uniform mat4 see; uniform vec3 middle; uniform float reach;
  out vec2 f;
  void main() {
    f = vec2(gl_VertexID & 1, gl_VertexID >> 1) * 2.0 - 1.0;
    gl_Position = see * vec4(middle + vec3(f.x, 0, f.y) * reach, 1);
  }`, `#version 300 es
  precision highp float;
  in vec2 f; uniform sampler2D shadow; uniform vec4 ink; uniform float dark;
  out vec4 result;
  void main() {
    float spin = fract(sin(dot(gl_FragCoord.xy, vec2(12.9898, 78.233))) * 43758.5) * 6.2832;
    float edge = 1.0 - smoothstep(0.35, 1.0, length(f)), sum = 0.0;
    for (int i = 0; i < 40; i++) {
      float r = sqrt((float(i) + 0.5) / 40.0), a = float(i) * 2.39996 + spin;
      sum += texture(shadow, f * 0.5 + 0.5 + vec2(cos(a), sin(a)) * r * 0.035).a * (1.35 - r * 0.7);
    }
    float shade = clamp(sum / 40.0, 0.0, 1.0) * dark * edge, bright = ink.a * edge;
    result = vec4(ink.rgb * bright, bright) * (1.0 - shade) + vec4(vec3(0.03, 0.015, 0.05) * shade, shade);
  }`];

let gl;

/** The one place where everything in space is drawn, before it is copied into its frame. */
function engine() {
  if (gl !== undefined) return gl;
  const canvas = document.createElement('canvas');
  const context = canvas.getContext('webgl2', { antialias: true, premultipliedAlpha: true, alpha: true });
  if (!context) return (gl = null);
  try {
    return (gl = prepare(canvas, context));
  } catch (error) {
    console.error(error);
    return (gl = null);
  }
}

/**
 * How large the place is on which everything in space is drawn, as `[width, height]`, or nothing while there is none.
 * It grows with the largest picture that is asked of it and does not get smaller by itself, so that two views of
 * different sizes do not make it anew at every picture. Whoever draws something much larger than a window on it, such
 * as an export in 4K, asks before and hands the answer to `shrink` afterwards.
 */
export const drawingSize = () => (gl ? [gl.canvas.width, gl.canvas.height] : null);

/** Makes the place as small again as it was, or as small as a new one if there was none. It never makes it larger. */
export function shrink(size) {
  if (!gl) return;
  const [wide, high] = size ?? [300, 150], { canvas } = gl;
  if (canvas.width > wide) canvas.width = wide;
  if (canvas.height > high) canvas.height = high;
}

function prepare(canvas, context) {
  const program = sources => {
    const made = context.createProgram();
    [context.VERTEX_SHADER, context.FRAGMENT_SHADER].forEach((kind, i) => {
      const shader = context.createShader(kind);
      context.shaderSource(shader, sources[i]);
      context.compileShader(shader);
      context.attachShader(made, shader);
    });
    context.linkProgram(made);
    if (!context.getProgramParameter(made, context.LINK_STATUS)) throw new Error(context.getProgramInfoLog(made) || 'a shader does not work');
    const places = {};
    for (let i = 0; i < context.getProgramParameter(made, context.ACTIVE_UNIFORMS); i++) {
      const { name } = context.getActiveUniform(made, i);
      places[name] = context.getUniformLocation(made, name);
    }
    return { made, places };
  };
  const shadow = context.createTexture(), below = context.createFramebuffer();
  context.bindTexture(context.TEXTURE_2D, shadow);
  context.texStorage2D(context.TEXTURE_2D, 1, context.RGBA8, 512, 512);
  for (const side of [context.TEXTURE_WRAP_S, context.TEXTURE_WRAP_T]) context.texParameteri(context.TEXTURE_2D, side, context.CLAMP_TO_EDGE);
  context.texParameteri(context.TEXTURE_2D, context.TEXTURE_MIN_FILTER, context.LINEAR);
  context.bindFramebuffer(context.FRAMEBUFFER, below);
  context.framebufferTexture2D(context.FRAMEBUFFER, context.COLOR_ATTACHMENT0, context.TEXTURE_2D, shadow, 0);
  const made = { canvas, context, body: program(BODY), floor: program(FLOOR), below, empty: context.createVertexArray() };
  // A driver can take everything away, for example after sleep. The next picture then starts from nothing.
  canvas.addEventListener('webglcontextlost', () => { gl = undefined; });
  return made;
}

function upload(context, mesh) {
  const array = context.createVertexArray(), buffers = [context.createBuffer(), context.createBuffer()];
  context.bindVertexArray(array);
  context.bindBuffer(context.ARRAY_BUFFER, buffers[0]);
  context.bufferData(context.ARRAY_BUFFER, mesh.vertices, context.STATIC_DRAW);
  context.bindBuffer(context.ELEMENT_ARRAY_BUFFER, buffers[1]);
  context.bufferData(context.ELEMENT_ARRAY_BUFFER, mesh.triangles, context.STATIC_DRAW);
  for (const i of [0, 1]) {
    context.enableVertexAttribArray(i);
    context.vertexAttribPointer(i, 3, context.FLOAT, false, 24, i * 12);
  }
  mesh.gpu = { context, array, buffers };
}

function free({ gpu }) {
  if (!gpu) return;
  const { context, array, buffers } = gpu;
  context.deleteVertexArray(array);
  buffers.forEach(buffer => context.deleteBuffer(buffer));
}

// ---------- the view ----------
export class SpaceView extends View {
  meshes = new Map();
  bodies = [];               // what the last picture showed, from which things are picked
  words = [];                // where its labels and numbers were on the screen

  constructor(id) {
    super(id);
    // What did not work for an earlier view may work now.
    if (gl === null) gl = undefined;
  }

  close() {
    this.meshes.forEach(free);
    this.meshes.clear();
  }

  update(scene, now, live) {
    const first = !this.space, starts = !first && scene.space.turn && !this.space.turn;
    this.space = scene.space;
    // A label goes along with its thing, so its place belongs to what moves.
    const nodes = scene.nodes.map((node, i) => ({ ...node, spot: scene.space.spots[i] }));
    if (first || this.asked !== String(scene.space.view)) {
      this.free = this.turning = false;
      this.asked = String(scene.space.view);
    } else if (starts) {
      // It turns on from where the person has turned it to.
      this.free = false;
      this.turning = true;
    }
    super.update({ ...scene, nodes }, now, live);
  }

  /** The assistant was asked for the side it is set to, or to go on turning. A person may have moved it since it was set. */
  aimed({ side }) {
    this.turning = !side;
    this.fit();
  }

  /** Brings everything into view, from where the scene wants to be seen or from where it has turned to. */
  fit() {
    this.free = false;
    if (!this.frameAim || !this.space) return;
    const { low, high, view, turn } = this.space;
    const target = low.map((v, i) => (v + high[i]) / 2);
    const [yaw, pitch] = this.turning && turn ? [this.aim.yaw, view[1]] : view;
    const camera = { target, yaw, pitch, far: 1 };
    // The distance from which every corner is inside the frame, from all sides if the scene turns.
    const outline = this.outline();
    const size = Math.hypot(...add(high, low, -1)) || 1;
    const [, , w, h] = this.frameAim, { top, side, bottom } = this.room();
    // How far to the right, up and behind the middle each point is, with its radius. Moving away changes none of that. All
    // in one row, because there can be a hundred thousand of them.
    const angles = turn ? ROUND : [yaw], seen = new Float64Array(angles.length * outline.length * 4);
    let next = 0;
    for (const angle of angles) {
      const { right, up, front } = stand({ ...camera, yaw: angle, shift: [0, 0] });
      for (const [point, r] of outline) {
        const p = add(point, target, -1);
        seen[next++] = dot(p, right); seen[next++] = dot(p, up); seen[next++] = dot(p, front); seen[next++] = r;
      }
    }
    const covers = far => {
      const tall = 1 / Math.tan(FOV / 2), broad = (tall * h) / w;
      let [left, low, right, high] = [Infinity, Infinity, -Infinity, -Infinity];
      for (let i = 0; i < seen.length; i += 4) {
        const depth = far + seen[i + 2], r = seen[i + 3], front = depth - r;
        if (front < size * 0.05) return null;
        // A little more than what a ball of this size covers, because it is seen at an angle.
        const more = (r * 1.1) / front, across = seen[i] / depth, up = seen[i + 1] / depth;
        if (across - more < left) left = across - more;
        if (across + more > right) right = across + more;
        if (up - more < low) low = up - more;
        if (up + more > high) high = up + more;
      }
      return [left * broad, low * tall, right * broad, high * tall];
    };
    let [near, far] = [size * 0.3, size * 60];
    for (let i = 0; i < 24; i++) {
      const middle = Math.sqrt(near * far), range = covers(middle);
      if (range && (range[2] - range[0]) * w <= 2 * (w - 2 * side) && (range[3] - range[1]) * h <= 2 * (h - top - bottom)) far = middle; else near = middle;
    }
    // Things rarely lie evenly around the middle of what is seen of them, so the picture is moved to where it fits.
    const range = covers(far) || [0, 0, 0, 0];
    const shift = [-(range[0] + range[2]) / 2, -(range[1] + range[3]) / 2 + (bottom - top) / h];
    this.aim = { ...camera, far, size, shift };
    // However often it has turned, the way back is never more than half a turn.
    if (this.camera) this.camera.yaw -= Math.round((this.camera.yaw - yaw) / (2 * Math.PI)) * 2 * Math.PI;
    // The first look comes round the corner, which shows at once that there is a corner.
    this.camera ??= { ...this.aim, yaw: yaw - (still.matches ? 0 : 0.5), far: far * (still.matches ? 1 : 1.12) };
  }

  /** The body of a shape. Those of the same form and size share it. */
  mesh(shape) {
    const name = meshKey(shape);
    if (!this.meshes.has(name)) this.meshes.set(name, MESHES[shape.shape](shape));
    return this.meshes.get(name);
  }

  /** Points that show how much room the scene takes, each with how far around it something can be. */
  outline() {
    const points = [];
    for (const { node, leaving } of this.actors.values()) {
      if (leaving) continue;
      points.push([node.spot, 0]);
      for (const shape of node.shapes) {
        if (shape.shape === 'tube') points.push(...this.mesh(shape).outline.map(([p, r]) => [add(shape.points[0], p), r]));
        if (shape.shape !== 'solid') continue;
        const round = shape.form === 'ball' ? 0.577 : 1;
        for (let i = 0; i < 8; i++) points.push([shape.center.map((c, k) => c + (i >> k & 1 ? 0.5 : -0.5) * round * shape.size[k]), 0]);
        if (shape.form === 'ball') for (let i = 0; i < 6; i++) points.push([shape.center.map((c, k) => c + (i % 3 === k ? (i < 3 ? 0.5 : -0.5) * shape.size[k] : 0)), 0]);
      }
    }
    return points.length ? points : [[[0, 0, 0], 0]];
  }

  room() {
    const [, , w, h] = this.frameAim, air = Math.min(1, w / 300, h / 400);
    // Labels stand above their things and reach past them.
    return { top: 112 * air, side: 80 * air, bottom: this.floor * air };
  }

  /** Dragging turns the scene. */
  pan(dx, dy) {
    this.free = true;
    this.turning = false;
    this.aim.yaw -= dx * 0.008;
    this.aim.pitch = Math.min(TIP[1], Math.max(TIP[0], this.aim.pitch + dy * 0.008));
    Object.assign(this.camera, { yaw: this.aim.yaw, pitch: this.aim.pitch });
  }

  zoom(factor) {
    this.free = true;
    const { aim } = this;
    aim.far = Math.min(aim.size * 60, Math.max(aim.size * 0.2, this.outside(aim) / factor));
    aim.far = this.outside(aim);
  }

  /**
   * How far away the camera has to be, at least as far as it is, so that nothing solid is around it or cut open right in
   * front of it.
   */
  outside(camera) {
    let { far } = camera;
    const { front } = stand(camera), back = front.map(c => -c), solid = this.bodies.filter(b => b.paint[3] >= 0.995 && !b.leaving);
    for (let i = 0; i < 24; i++) {
      // What is nearer to the eye than this is not drawn. So from here to the eye there has to be nothing.
      const near = far * (1 - NEAR * 2), from = add(camera.target, back, near);
      const ways = solid.map(b => struck(b, from, back)).filter(way => way && (way.inside || way.near <= far - near));
      if (!ways.length) break;
      far = ((near + Math.max(...ways.map(way => way.near))) / (1 - NEAR * 2)) * 1.0001;
    }
    return far;
  }

  toSurface(x, y) {
    return [x, y];
  }

  /** What is under a point on the screen, or very near to it: a label, or else the nearest body. */
  hit(sx, sy) {
    if (!this.see) return null;
    const label = this.words.find(({ box: [x, y, right, low] }) => sx >= x - 3 && sx <= right + 3 && sy >= y - 3 && sy <= low + 3);
    let node = label?.node ?? this.under(sx, sy);
    if (!node) {
      // A thin rod or ring is hard to hit exactly, so the nearest one is meant.
      let nearest = REACH;
      for (const body of this.bodies) {
        const { leaving, mesh, center, scale } = body;
        if (leaving || !mesh.course) continue;
        const away = beside(drawnCourse(body).map(p => this.onScreen(add(center, p, scale))), sx, sy);
        if (away < nearest) [nearest, node] = [away, body.node];
      }
    }
    return node ? { ...node, at: [sx, sy] } : null;
  }

  under(sx, sy) {
    const [fx, fy, w, h] = this.frame, { eye, right, up, front, shift } = stand(this.seen);
    const [x, y] = [((sx - fx) / w) * 2 - 1 - shift[0], 1 - ((sy - fy) / h) * 2 - shift[1]];
    const tall = Math.tan(FOV / 2);
    const way = unit(add(add(front, right, (x * tall * w) / h), up, y * tall));
    // What is too near to be drawn cannot be meant, and neither can a solid that is seen from inside.
    const start = add(eye, way, (this.seen.far * NEAR) / dot(way, front));
    const struckAt = this.bodies.filter(body => !body.leaving).map(body => ({ body, ...struck(body, start, way) })).filter(({ body, near, inside }) => near && !(inside && body.paint[3] >= 0.995));
    struckAt.sort((a, b) => a.near - b.near);
    let found = struckAt[0];
    // Through glass you see, and mean, what is inside of it.
    while (found && found.body.paint[3] < 0.995) {
      const inside = struckAt.find(({ near }) => near > found.near && near < found.far);
      if (!inside) break;
      found = inside;
    }
    return found?.body.node;
  }

  onScreen(point) {
    const [fx, fy, w, h] = this.frame, [x, y, depth] = project(this.see, point);
    // What is nearer than this is not drawn.
    return depth > this.seen.far * NEAR ? [fx + ((x + 1) / 2) * w, fy + ((1 - y) / 2) * h, depth] : null;
  }

  draw(ctx, now, elapsed, look) {
    const ease = still.matches ? 1 : 1 - Math.exp(-elapsed / 150);
    let moving = false;
    const follow = (value, aim, slack) => {
      if (Math.abs(aim - value) < slack || ease === 1) return aim;
      moving = true;
      return lerp(value, aim, ease);
    };
    this.frame = this.frame.map((v, i) => follow(v, this.frameAim[i], 0.4));
    const { camera, aim } = this;
    if (this.space.turn && !this.free && !still.matches) {
      aim.yaw += elapsed * 0.00016;
      this.turning = true;
      moving = true;
    }
    camera.yaw = follow(camera.yaw, aim.yaw, 0.0005);
    camera.pitch = follow(camera.pitch, aim.pitch, 0.0005);
    camera.far = follow(camera.far, aim.far, aim.far * 0.0005);
    camera.target = camera.target.map((v, i) => follow(v, aim.target[i], aim.size * 0.0005));
    camera.shift = camera.shift.map((v, i) => follow(v, aim.shift[i], 0.0005));
    camera.size = aim.size;

    const [fx, fy, w, h] = this.frame;
    const poses = [];
    for (const [key, actor] of this.actors) {
      const ended = actor.done(now);
      if (ended && actor.leaving) { this.actors.delete(key); continue; }
      if (!ended) moving = true;
      if (now < actor.start && !actor.from) continue;
      if (this.lit.has(key)) moving = true;
      poses.push({ key, node: actor.node, leaving: actor.leaving, pose: actor.pose(now), glow: this.lit.has(key) ? this.glow(key, now) : 0 });
    }
    this.gather(poses);
    this.seen = { ...camera, far: this.outside(camera) };
    this.see = lens(this.seen, w, h);
    ctx.save();
    ctx.beginPath();
    ctx.rect(fx, fy, w, h);
    ctx.clip();
    const drawn = this.drawBodies(w, h, look.pixels);
    if (drawn) ctx.drawImage(drawn.canvas, 0, drawn.canvas.height - drawn.high, drawn.wide, drawn.high, fx, fy, w, h);
    else if (this.bodies.length) this.excuse(ctx);
    this.drawLabels(ctx, poses, look);
    ctx.restore();
    return moving;
  }

  /** Says why there is nothing to see but words. */
  excuse(ctx) {
    const [fx, fy, w, h] = this.frame;
    ctx.save();
    ctx.translate(fx + w / 2, fy + h / 2 - 30);
    const lines = ['This browser cannot draw in three dimensions.', 'Turn on WebGL 2, or ask for a flat drawing.'];
    DRAW.text(ctx, { at: [0, 0], lines, size: 16, leading: 1.4, weight: 500, font: 'body', fill: 'soft', align: 'center' });
    ctx.restore();
  }

  /** Finds out which bodies there are at this moment, and makes their meshes. */
  gather(poses) {
    const used = new Set();
    this.bodies = [];
    for (const { key, node, leaving, pose, glow } of poses) {
      for (const { shape, alpha } of pose.shapes) {
        if (!MESHES[shape.shape]) continue;
        const whole = shape.shape === 'solid', mesh = this.mesh(shape);
        used.add(meshKey(shape));
        const [r, g, b, a] = rgba(shape.fill);
        const paint = [r / 255, g / 255, b / 255, a * alpha * pose.alpha];
        this.bodies.push({ key, node, leaving, mesh, center: whole ? shape.center : shape.points[0], scale: whole ? pose.scale : 1, part: whole ? 1 : pose.drawn, glow, thin: thinness(shape, this.aim.size), paint });
      }
    }
    for (const [name, mesh] of this.meshes) if (!used.has(name)) { free(mesh); this.meshes.delete(name); }
  }

  drawBodies(w, h, pixels) {
    const made = engine();
    if (!made) return null;
    const { canvas, context: g, body, floor, below, empty } = made;
    const [wide, high] = [Math.max(1, Math.round(w * pixels)), Math.max(1, Math.round(h * pixels))];
    if (canvas.width < wide) canvas.width = wide;
    if (canvas.height < high) canvas.height = high;
    const light = color('canvas')[0] > 128 ? 1 : 0;
    const { low, high: top } = this.space;
    const { bodies } = this, { eye } = this.see;
    for (const { mesh } of bodies) if (mesh.gpu?.context !== g) upload(g, mesh);

    const send = ({ places }, values) => {
      for (const [name, value] of Object.entries(values)) {
        const place = places[name];
        if (place === undefined) continue;
        if (typeof value === 'number') name === 'shadow' ? g.uniform1i(place, value) : g.uniform1f(place, value);
        else if (value.length === 16) g.uniformMatrix4fv(place, false, value);
        else g[`uniform${value.length}fv`](place, value);
      }
    };
    const drawBody = (item, more = {}, from = eye) => {
      const { mesh, center, scale, glow, thin, paint } = item;
      send(body, { center: add(center, from, -1), scale, glow, thin, paint, swell: 0, flat_: 0, ...more });
      g.bindVertexArray(mesh.gpu.array);
      g.drawElements(g.TRIANGLES, shownPart(item), g.UNSIGNED_INT, 0);
    };

    // Seen from above, every body leaves its outline on the floor, fainter the higher it hangs.
    const middle = [(low[0] + top[0]) / 2, low[1], (low[2] + top[2]) / 2];
    const reach = Math.max(top[0] - low[0], top[2] - low[2], (top[1] - low[1]) * 0.6) * 1.15 || 1;
    g.enable(g.BLEND);
    g.disable(g.CULL_FACE);
    g.disable(g.DEPTH_TEST);
    g.useProgram(body.made);
    g.bindFramebuffer(g.FRAMEBUFFER, below);
    g.viewport(0, 0, 512, 512);
    g.clearColor(0, 0, 0, 0);
    g.clear(g.COLOR_BUFFER_BIT);
    g.blendEquation(g.MAX);
    const tall = Math.max(top[1] - low[1], reach * 0.5);
    send(body, { see: [1 / reach, 0, 0, 0, 0, 0, 0, 0, 0, 1 / reach, 0, 0, 0, 0, 0, 1] });
    for (const item of bodies) {
      const [, , , a] = item.paint, height = item.center[1] + item.mesh.low[1] - low[1];
      drawBody(item, { flat_: 1, paint: [0, 0, 0, a * Math.exp((-1.8 * Math.max(0, height)) / tall)] }, middle);
    }
    g.blendEquation(g.FUNC_ADD);
    g.blendFunc(g.ONE, g.ONE_MINUS_SRC_ALPHA);

    g.bindFramebuffer(g.FRAMEBUFFER, null);
    g.viewport(0, 0, wide, high);
    g.clear(g.COLOR_BUFFER_BIT | g.DEPTH_BUFFER_BIT);
    g.enable(g.DEPTH_TEST);
    g.enable(g.CULL_FACE);
    const shine = light ? color('amber').slice(0, 3).map(c => c / 255) : [1, 1, 1];
    send(body, { see: this.see.matrix, shine, light });
    const clear = bodies.filter(b => b.paint[3] < 0.995), whole = bodies.filter(b => b.paint[3] >= 0.995);
    whole.forEach(item => drawBody(item));
    // What is pointed at gets an edge: the same body, a little larger and seen from inside.
    g.cullFace(g.FRONT);
    const ink = color('ink').slice(0, 3).map(c => c / 255);
    for (const item of bodies) if (this.pointed.has(item.key)) drawBody(item, { flat_: 1, paint: [...ink, 1], swell: (this.seen.far * Math.tan(FOV / 2) * 7) / h });
    g.cullFace(g.BACK);

    g.disable(g.CULL_FACE);
    g.depthMask(false);
    g.useProgram(floor.made);
    g.bindVertexArray(empty);
    // Just below the lowest body, so that the two do not flicker.
    send(floor, { see: this.see.matrix, middle: add(add(middle, [0, -0.002 * reach, 0]), eye, -1), reach: reach * 1.6, shadow: 0, ink: [...ink, light ? 0.035 : 0.075], dark: light ? 0.3 : 0.75 });
    if (eye[1] > low[1]) g.drawArrays(g.TRIANGLE_STRIP, 0, 4);

    g.enable(g.CULL_FACE);
    g.useProgram(body.made);
    // Glass that lies exactly on something would flicker, so what is behind it wins.
    g.enable(g.POLYGON_OFFSET_FILL);
    g.polygonOffset(1, 2);
    layers(clear, stand(this.seen).front).forEach(({ item, front }) => {
      g.cullFace(front ? g.BACK : g.FRONT);
      drawBody(item);
    });
    g.disable(g.POLYGON_OFFSET_FILL);
    g.depthMask(true);
    return { canvas, wide, high };
  }

  /**
   * Words face the viewer and keep their size. Where they would cover each other, the farther one moves up. Numbers go
   * where there is room left, because each of them has to be readable.
   */
  drawLabels(ctx, poses, look) {
    const taken = [], amber = color('amber'), solid = new Set(this.bodies.map(body => body.key));
    const covers = ([x, y, right, low]) => taken.find(t => x < t[2] && right > t[0] && y < t[3] && low > t[1]);
    const placed = poses.map(pose => ({ ...pose, at: pose.pose.spot && this.onScreen(pose.pose.spot) })).filter(item => item.at);
    placed.sort((a, b) => a.at[2] - b.at[2]);
    this.words = [];
    for (const item of placed) {
      const { key, node, leaving, pose, glow, at } = item, boxes = [];
      for (const { shape, alpha } of pose.shapes) {
        if (shape.shape !== 'text') continue;
        ctx.font = `${shape.weight} ${shape.size}px Figtree, system-ui, sans-serif`;
        const wide = Math.max(...shape.lines.map(line => ctx.measureText(line).width)) / 2 + 5, high = shape.lines.length * shape.size * shape.leading;
        // At the side of the frame it moves in, but goes along with a thing that leaves the frame.
        const [fx, , fw] = this.frame, middle = Math.min(Math.max(fx + wide, fx + fw - wide), Math.max(fx + wide, at[0]));
        const x = at[0] + Math.min(wide, Math.max(-wide, middle - at[0]));
        const top = at[1] + shape.at[1], home = [x - wide, top, x + wide, top + high];
        // Up past everything that is in the way, or down if there is no room.
        const free = way => {
          const box = [...home];
          for (let other; (other = covers(box));) {
            const by = way < 0 ? other[1] - box[3] - 1 : other[3] - box[1] + 1;
            [box[1], box[3]] = [box[1] + by, box[3] + by];
          }
          return box;
        };
        const up = free(-1), box = up[1] < this.frame[1] && home[1] >= this.frame[1] ? free(1) : up;
        boxes.push(box);
        item.below = shape.at[1] >= 0;
        item.rise = top - box[1];
        item.x = x;
        if (!leaving) this.words.push({ node, box });
        if (Math.abs(item.rise) > high * 1.5) line(ctx, at, [at[0], item.rise > 0 ? box[3] : box[1]], 'ink/30', pose.alpha * alpha);
        ctx.save();
        ctx.translate(x, at[1] - item.rise);
        ctx.globalAlpha = pose.alpha * alpha * Math.min(1, Math.max(0, pose.drawn * 1.5 - 0.5));
        DRAW.text(ctx, glow ? { ...shape, fill: rgba(shape.fill).map((v, i) => lerp(v, amber[i], glow)) } : shape);
        // Words that float have no body that could get an edge.
        if (this.pointed.has(key) && !solid.has(key)) {
          ctx.strokeStyle = css(color('ink'));
          ctx.lineWidth = 2;
          ctx.beginPath();
          ctx.roundRect(-wide - 3, shape.at[1] - 3, wide * 2 + 6, high + 6, 9);
          ctx.stroke();
        }
        ctx.restore();
      }
      // Its old words and its new ones do not make room for each other.
      taken.push(...boxes);
    }
    if (look.numbers <= 0.01) return;
    const [fx, fy, w, h] = this.frame;
    for (const { node, leaving, at, x: middle = at[0], below, rise = 0 } of placed) {
      if (!node.n || leaving) continue;
      const wide = Math.max(26, 15 + String(node.n).length * 9) / 2 + 1;
      const home = [middle, at[1] - rise + (below ? -9 : 9)];
      const room = SPOTS.map(([x, y]) => [home[0] + x * (wide * 2 + 2), home[1] + y * 29]).find(([x, y]) => {
        const box = [x - wide, y - 14, x + wide, y + 14];
        return !covers(box) && box[0] >= fx && box[1] >= fy && box[2] <= fx + w && box[3] <= fy + h;
      });
      const [x, y] = room || home, box = [x - wide, y - 14, x + wide, y + 14];
      taken.push(box);
      if (look.numbers > 0.5) this.words.push({ node, box });
      if (Math.hypot(x - home[0], y - home[1]) > 1) {
        // Away from its thing, a number says where it belongs.
        line(ctx, at, [x, y], 'ink/50', look.numbers);
      }
      drawNumber(ctx, { ...node, at: [x - 4, y - 2], area: [0, 0, 0, 0], shapes: [] }, look.numbers, 1);
    }
  }
}

/** Leads from what has moved out of the way to where it belongs. */
function line(ctx, from, to, paint, alpha) {
  ctx.save();
  ctx.strokeStyle = css(color(paint));
  ctx.globalAlpha = alpha;
  ctx.lineWidth = 1.5;
  ctx.beginPath();
  ctx.moveTo(from[0], from[1]);
  ctx.lineTo(to[0], to[1]);
  ctx.stroke();
  ctx.restore();
}

/** The course of a rod or a ring as far as it is drawn. */
function drawnCourse(body) {
  const { course, until } = body.mesh, end = body.part < 1 && until ? until(shownPart(body)) : Infinity, whole = Math.floor(end);
  if (end >= course.length - 1) return course;
  return [...course.slice(0, whole + 1), course[whole].map((v, k) => lerp(v, course[whole + 1][k], end - whole))];
}

/** How near a point on the screen is to a course there. */
function beside(course, x, y) {
  let nearest = Infinity;
  for (let i = 1; i < course.length; i++) {
    const [a, b] = [course[i - 1], course[i]];
    if (!a || !b) continue;
    const [dx, dy] = [b[0] - a[0], b[1] - a[1]];
    const t = Math.min(1, Math.max(0, ((x - a[0]) * dx + (y - a[1]) * dy) / (dx * dx + dy * dy || 1)));
    nearest = Math.min(nearest, Math.hypot(x - a[0] - dx * t, y - a[1] - dy * t));
  }
  return nearest;
}

/** Where a number can go, in its own widths and heights: the nearest first, and rather up than down. */
const SPOTS = [];
for (let x = -5; x <= 5; x++) for (let y = -6; y <= 3; y++) SPOTS.push([x, y]);
const far = ([x, y]) => Math.hypot(x, y > 0 ? y * 1.5 : y);
SPOTS.sort((a, b) => far(a) - far(b));

/**
 * The near and the far sides of glass bodies, in the order in which someone who looks this way sees them, from the back
 * to the front. A glass inside another is behind the front of that one, and before its back, whatever their forms are.
 */
export function layers(items, way) {
  const sides = items.flatMap(item => {
    const { mesh: { vertices: v }, scale } = item, from = dot(item.center, way);
    let [near, far] = [Infinity, -Infinity];
    for (let i = 0; i < v.length; i += 6) {
      const deep = v[i] * way[0] + v[i + 1] * way[1] + v[i + 2] * way[2];
      if (deep < near) near = deep;
      if (deep > far) far = deep;
    }
    return [{ item, front: false, away: from + far * scale }, { item, front: true, away: from + near * scale }];
  });
  return sides.sort((a, b) => b.away - a.away || a.front - b.front || (a.item.key < b.item.key ? -1 : 1));
}

/** How many corners of its triangles are drawn, while a tube still grows. */
const shownPart = ({ mesh, part }) => Math.ceil((mesh.triangles.length / 3) * part) * 3;

/** From 0 to 1, for tubes and rings that are thin compared to the whole scene. */
function thinness({ thick, form, detail }, size) {
  const width = thick ?? (form === 'ring' ? detail : Infinity);
  return Math.min(0.8, Math.max(0, 1 - width / size / 0.03));
}

/** Where the camera stands and which way it looks. `shift` moves the finished picture. */
function stand({ target, yaw, pitch, far, shift }) {
  const back = [Math.sin(yaw) * Math.cos(pitch), Math.sin(pitch), Math.cos(yaw) * Math.cos(pitch)];
  const right = [Math.cos(yaw), 0, -Math.sin(yaw)];
  return { eye: add(target, back, far), front: back.map(c => -c), right, up: cross(back, right), shift };
}

/** What is nearer to the eye than this part of its distance is not drawn. */
const NEAR = 0.01;

/** From space to the screen: where the eye is, and what happens to a point relative to it, column by column. */
export function lens(camera, w, h) {
  const { eye, front, right, up, shift } = stand(camera);
  const f = 1 / Math.tan(FOV / 2), near = camera.far * NEAR, far = camera.far * 6 + (camera.size || 0) * 2;
  const [a, b] = [(near + far) / (near - far), (2 * near * far) / (near - far)];
  const rows = [
    [...right.map((c, i) => (c * f * h) / w + front[i] * shift[0]), 0],
    [...up.map((c, i) => c * f + front[i] * shift[1]), 0],
    [...front.map(c => -c * a), b],
    [...front, 0],
  ];
  return { eye, matrix: [0, 1, 2, 3].flatMap(column => rows.map(row => row[column])) };
}

export function project({ eye, matrix: m }, point) {
  const [x, y, z] = add(point, eye, -1);
  const at = row => m[row] * x + m[row + 4] * y + m[row + 8] * z + m[row + 12], w = at(3);
  return [at(0) / w, at(1) / w, w];
}

/**
 * Where a ray goes into a body and where it leaves it for the last time, and whether it begins `inside`. Nothing if it
 * passes by.
 */
export function struck(body, eye, way) {
  const { mesh: { vertices: v, triangles, middle, radius }, center, scale } = body;
  const from = add(eye, center, -1).map(c => c / scale), to = add(middle, from, -1);
  const along = dot(to, way), reach = radius * 1.001;
  if (dot(to, to) - along * along > reach * reach || along < -reach) return null;
  const corner = i => [v[i * 6], v[i * 6 + 1], v[i * 6 + 2]];
  let near = Infinity, far = 0, inside = false;
  for (let i = 0, end = shownPart(body); i < end; i += 3) {
    const a = corner(triangles[i]), ab = add(corner(triangles[i + 1]), a, -1), ac = add(corner(triangles[i + 2]), a, -1);
    const p = cross(way, ac), det = dot(ab, p);
    if (!det) continue;
    const s = add(from, a, -1), u = dot(s, p) / det;
    if (u < 0 || u > 1) continue;
    const q = cross(s, ab), w = dot(way, q) / det, t = dot(ac, q) / det;
    if (w < 0 || u + w > 1 || t <= 0) continue;
    // It meets the back of a triangle first if it comes from inside.
    if (t < near) [near, inside] = [t, det < 0];
    far = Math.max(far, t);
  }
  return far ? { near: near * scale, far: far * scale, inside } : null;
}
