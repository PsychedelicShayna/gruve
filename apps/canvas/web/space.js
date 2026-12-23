// Scenes in three dimensions. A scene here is the same list of nodes as anywhere else; only its shapes are bodies, which
// are lit and turned with WebGL. Labels, numbers and everything about arriving and moving are shared with the painter.
import { color } from './palette.js';
import { DRAW, View, drawNumber, lerp, rgba, still } from './painter.js';

const FOV = 0.62;
/** How far a flat scene can be tipped, in radians: from just below the floor to straight above. */
const TIP = [-0.35, 1.54];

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

  done() {
    return { vertices: new Float32Array(this.vertices), triangles: new Uint32Array(this.triangles) };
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
  } else {
    const high = size[axis] / 2, bottom = size[(axis + 1) % 3] / 2, top = bottom * detail;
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
    // A sheet runs from bottom to top here, so its triangles face inwards.
    mesh.triangles.reverse();
  }
  return mesh.done();
}

/** A smooth course through the points, close enough together to look round. */
function smooth(points, closed) {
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

function tube({ points, thick, closed, heads }) {
  const mesh = new Mesh(), course = smooth(points, closed), r = thick / 2;
  const total = course.slice(1).reduce((sum, p, i) => sum + Math.hypot(...add(p, course[i], -1)), 0);
  const long = Math.min(thick * 5, total * 0.4), wide = thick * 1.9;
  const way = i => {
    const last = course.length - 1;
    const [a, b] = closed && (i === 0 || i === last) ? [course[last - 1], course[1]] : [course[Math.max(i - 1, 0)], course[Math.min(i + 1, last)]];
    return unit(add(b, a, -1));
  };
  // An arrow's rod ends inside its head.
  const rod = course.map(p => [...p]);
  if (heads[0]) rod[0] = add(rod[0], way(0), long * 0.8);
  if (heads[1]) rod[rod.length - 1] = add(rod.at(-1), way(rod.length - 1), -long * 0.8);
  // The frame is carried along the course, so that the tube does not twist.
  let [u] = around(way(0));
  const frames = rod.map((p, i) => {
    const d = way(i);
    u = unit(add(u, d, -dot(u, d)));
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
    mesh.sheet(4, 14, (v, t) => {
      const lift = (v * Math.PI) / 2, angle = t * 2 * Math.PI * side;
      const n = add(add(d.map(c => c * side * Math.cos(lift)), a, Math.sin(lift) * Math.cos(angle)), b, Math.sin(lift) * Math.sin(angle));
      return [add(p, n, r), n];
    });
  };
  if (!heads[0]) cap(0, -1); else cone(course[0], way(0).map(c => -c));
  mesh.sheet(frames.length - 1, 14, (_v, t, i) => {
    const [p, a, b] = frames[i], angle = t * 2 * Math.PI;
    const n = add(a.map(c => c * Math.cos(angle)), b, Math.sin(angle));
    return [add(p, n, r), n];
  });
  if (!heads[1]) cap(-1, 1); else cone(course.at(-1), way(course.length - 1));
  return mesh.done();
}

const MESHES = { solid, tube };

// ---------- WebGL ----------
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
  in vec3 n, p; uniform vec4 paint; uniform vec3 eye, shine; uniform float glow, flat_, light, thin;
  out vec4 result;
  void main() {
    if (flat_ > 0.5) { result = vec4(paint.rgb * paint.a, paint.a); return; }
    vec3 look = normalize(eye - p), m = normalize(gl_FrontFacing ? n : -n);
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
  gl = { canvas, context, body: program(BODY), floor: program(FLOOR), below, empty: context.createVertexArray(), lost: false };
  // A driver can take everything away, for example after sleep. The next picture then starts from nothing.
  canvas.addEventListener('webglcontextlost', () => { gl = undefined; });
  return gl;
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
  return { context, array, buffers, ...mesh };
}

function free({ context, array, buffers }) {
  context.deleteVertexArray(array);
  buffers.forEach(buffer => context.deleteBuffer(buffer));
}

// ---------- the view ----------
export class SpaceView extends View {
  meshes = new Map();
  turning = 0;

  update(scene, now, live) {
    const first = !this.space;
    this.space = scene.space;
    this.spots = new Map(scene.nodes.map((node, i) => [node.key, scene.space.spots[i]]));
    if (first || this.asked !== String(scene.space.view)) {
      this.free = false;
      this.asked = String(scene.space.view);
    }
    super.update(scene, now, live);
  }

  /** Brings everything into view, from where the scene wants to be seen or from where the person has turned it. */
  fit(keep = false) {
    if (!keep) this.free = false;
    if (!this.frameAim || !this.space) return;
    const { low, high, view, turn } = this.space;
    const target = low.map((v, i) => (v + high[i]) / 2);
    const [yaw, pitch] = this.free ? [this.aim.yaw, this.aim.pitch] : view;
    const camera = { target, yaw, pitch, far: 1 };
    // The distance from which every corner is inside the frame, from all sides if the scene turns.
    const outline = this.outline();
    const size = Math.max(Math.hypot(...add(high, low, -1)), 1e-3);
    const [, , w, h] = this.frameAim, { top, side, bottom } = this.room();
    const covers = far => {
      const range = [Infinity, Infinity, -Infinity, -Infinity];
      for (const angle of turn ? [0, 0.8, 1.6, 2.4, 3.2, 4, 4.8, 5.6] : [yaw]) {
        const see = lens({ ...camera, yaw: angle, far, shift: [0, 0] }, w, h);
        for (const point of outline) {
          const [x, y, depth] = project(see, point);
          if (depth < size * 0.05) return null;
          range[0] = Math.min(range[0], x); range[1] = Math.min(range[1], y);
          range[2] = Math.max(range[2], x); range[3] = Math.max(range[3], y);
        }
      }
      return range;
    };
    let [near, far] = [size * 0.3, size * 60];
    for (let i = 0; i < 24; i++) {
      const middle = Math.sqrt(near * far), range = covers(middle);
      if (range && (range[2] - range[0]) * w <= 2 * (w - 2 * side) && (range[3] - range[1]) * h <= 2 * (h - top - bottom)) far = middle; else near = middle;
    }
    // Things rarely lie evenly around the middle of what is seen of them, so the picture is moved to where it fits.
    const range = covers(far);
    const shift = [-(range[0] + range[2]) / 2, -(range[1] + range[3]) / 2 + (bottom - top) / h];
    this.aim = { ...camera, far, size, shift };
    // The first look comes round the corner, which shows at once that there is a corner.
    this.camera ??= { ...this.aim, yaw: yaw - (still.matches ? 0 : 0.5), far: far * (still.matches ? 1 : 1.12) };
  }

  /** Points that show how much room the scene takes. */
  outline() {
    const points = [];
    for (const { node, leaving } of this.actors.values()) {
      if (leaving) continue;
      points.push(this.spots.get(node.key));
      for (const shape of node.shapes) {
        if (shape.shape === 'tube') points.push(...shape.points);
        if (shape.shape !== 'solid') continue;
        const round = shape.form === 'ball' ? 0.577 : 1;
        for (let i = 0; i < 8; i++) points.push(shape.center.map((c, k) => c + (i >> k & 1 ? 0.5 : -0.5) * round * shape.size[k]));
        if (shape.form === 'ball') for (let i = 0; i < 6; i++) points.push(shape.center.map((c, k) => c + (i % 3 === k ? (i < 3 ? 0.5 : -0.5) * shape.size[k] : 0)));
      }
    }
    return points.length ? points : [[0, 0, 0]];
  }

  room() {
    const [, , w, h] = this.frameAim, air = Math.min(1, w / 300, h / 400);
    // Labels stand above their things and reach past them.
    return { top: 112 * air, side: 80 * air, bottom: this.floor * air };
  }

  /** Dragging turns the scene. */
  pan(dx, dy) {
    this.free = true;
    this.turning = 0;
    this.aim.yaw -= dx * 0.008;
    this.aim.pitch = Math.min(TIP[1], Math.max(TIP[0], this.aim.pitch + dy * 0.008));
    Object.assign(this.camera, { yaw: this.aim.yaw, pitch: this.aim.pitch });
  }

  zoom(factor) {
    this.free = true;
    this.aim.far = Math.min(this.aim.size * 60, Math.max(this.aim.size * 0.2, this.aim.far / factor));
  }

  toSurface(x, y) {
    return [x, y];
  }

  /** The nearest body under a point on the screen. */
  hit(sx, sy) {
    if (!this.camera) return null;
    const [fx, fy, w, h] = this.frame, { eye, right, up, front, shift } = stand(this.camera);
    const [x, y] = [((sx - fx) / w) * 2 - 1 - shift[0], 1 - ((sy - fy) / h) * 2 - shift[1]];
    const tall = Math.tan(FOV / 2);
    const way = unit(add(add(front, right, (x * tall * w) / h), up, y * tall));
    let nearest = Infinity, found = null;
    for (const { node, leaving } of this.actors.values()) {
      if (leaving) continue;
      for (const shape of node.shapes) {
        const mesh = this.meshes.get(shape);
        const at = mesh && struck(mesh, add(eye, shape.center || [0, 0, 0], -1), way);
        if (at && at < nearest) [nearest, found] = [at, node];
      }
      const place = this.onScreen(this.spots.get(node.key)), [ax, ay, aw, ah] = node.area;
      const words = node.shapes.some(s => s.shape === 'text');
      if (words && place && Math.abs(sx - place[0]) < aw / 2 + 4 && Math.abs(sy - place[1] + (ah * 0.6 + 8)) < ah) return { ...node, at: [ax, ay] };
    }
    return found && { ...found, at: [sx, sy] };
  }

  onScreen(point) {
    const [fx, fy, w, h] = this.frame, [x, y, depth] = project(this.see, point);
    return depth > 0 ? [fx + ((x + 1) / 2) * w, fy + ((1 - y) / 2) * h, depth] : null;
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
    this.see = lens(camera, w, h);
    ctx.save();
    ctx.beginPath();
    ctx.rect(fx, fy, w, h);
    ctx.clip();
    const drawn = this.drawBodies(poses, w, h, look.pixels);
    if (drawn) ctx.drawImage(drawn.canvas, 0, drawn.canvas.height - drawn.high, drawn.wide, drawn.high, fx, fy, w, h);
    this.drawLabels(ctx, poses, look);
    ctx.restore();
    return moving;
  }

  drawBodies(poses, w, h, pixels) {
    const made = engine();
    if (!made) return null;
    const { canvas, context: g, body, floor, below, empty } = made;
    const [wide, high] = [Math.max(1, Math.round(w * pixels)), Math.max(1, Math.round(h * pixels))];
    if (canvas.width < wide) canvas.width = wide;
    if (canvas.height < high) canvas.height = high;
    const light = color('canvas')[0] > 128 ? 1 : 0;
    const { low, high: top } = this.space;
    const used = new Set(), bodies = [];
    for (const { key, pose, glow } of poses) {
      for (const { shape, alpha } of pose.shapes) {
        if (!MESHES[shape.shape]) continue;
        used.add(shape);
        let mesh = this.meshes.get(shape);
        if (mesh?.context !== g) this.meshes.set(shape, (mesh = upload(g, MESHES[shape.shape](shape))));
        const [r, gr, b, a] = rgba(shape.fill), center = shape.center || [0, 0, 0];
        bodies.push({ key, mesh, center, scale: shape.center ? pose.scale : 1, part: shape.center ? 1 : pose.drawn, glow, thin: thinness(shape, this.aim.size), paint: [r / 255, gr / 255, b / 255, a * alpha * pose.alpha] });
      }
    }
    for (const [shape, mesh] of this.meshes) if (!used.has(shape)) { free(mesh); this.meshes.delete(shape); }

    const send = ({ places }, values) => {
      for (const [name, value] of Object.entries(values)) {
        const place = places[name];
        if (place === undefined) continue;
        if (typeof value === 'number') name === 'shadow' ? g.uniform1i(place, value) : g.uniform1f(place, value);
        else if (value.length === 16) g.uniformMatrix4fv(place, false, value);
        else g[`uniform${value.length}fv`](place, value);
      }
    };
    const drawBody = ({ mesh, center, scale, part, glow, thin, paint }, more = {}) => {
      send(body, { center, scale, glow, thin, paint, swell: 0, flat_: 0, ...more });
      g.bindVertexArray(mesh.array);
      g.drawElements(g.TRIANGLES, Math.ceil((mesh.triangles.length / 3) * part) * 3, g.UNSIGNED_INT, 0);
    };

    // Seen from above, every body leaves its outline on the floor, fainter the higher it hangs.
    const middle = [(low[0] + top[0]) / 2, low[1], (low[2] + top[2]) / 2];
    const reach = Math.max(top[0] - low[0], top[2] - low[2], (top[1] - low[1]) * 0.6) * 1.15 + 1e-4;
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
    send(body, { see: [1 / reach, 0, 0, 0, 0, 0, 0, 0, 0, 1 / reach, 0, 0, -middle[0] / reach, -middle[2] / reach, 0, 1], eye: [0, 0, 0] });
    for (const item of bodies) {
      const [, , , a] = item.paint, height = item.mesh.lowest ??= lowest(item.mesh);
      drawBody(item, { flat_: 1, paint: [0, 0, 0, a * Math.exp((-1.8 * Math.max(0, item.center[1] + height - low[1])) / tall)] });
    }
    g.blendEquation(g.FUNC_ADD);
    g.blendFunc(g.ONE, g.ONE_MINUS_SRC_ALPHA);

    g.bindFramebuffer(g.FRAMEBUFFER, null);
    g.viewport(0, 0, wide, high);
    g.clear(g.COLOR_BUFFER_BIT | g.DEPTH_BUFFER_BIT);
    g.enable(g.DEPTH_TEST);
    g.enable(g.CULL_FACE);
    const { eye } = stand(this.camera);
    const shine = light ? color('amber').slice(0, 3).map(c => c / 255) : [1, 1, 1];
    send(body, { see: this.see, eye, shine, light });
    const clear = bodies.filter(b => b.paint[3] < 0.995), whole = bodies.filter(b => b.paint[3] >= 0.995);
    whole.forEach(item => drawBody(item));
    // What is pointed at gets an edge: the same body, a little larger and seen from inside.
    g.cullFace(g.FRONT);
    const ink = color('ink').slice(0, 3).map(c => c / 255);
    for (const item of bodies) if (this.pointed.has(item.key)) drawBody(item, { flat_: 1, paint: [...ink, 1], swell: (this.camera.far * Math.tan(FOV / 2) * 7) / h });
    g.cullFace(g.BACK);

    g.disable(g.CULL_FACE);
    g.depthMask(false);
    g.useProgram(floor.made);
    g.bindVertexArray(empty);
    // Just below the lowest body, so that the two do not flicker.
    send(floor, { see: this.see, middle: add(middle, [0, -0.002 * reach, 0]), reach: reach * 1.6, shadow: 0, ink: [...ink, light ? 0.035 : 0.075], dark: light ? 0.3 : 0.75 });
    if (eye[1] > low[1]) g.drawArrays(g.TRIANGLE_STRIP, 0, 4);

    g.enable(g.CULL_FACE);
    g.useProgram(body.made);
    // Glass that lies exactly on something would flicker, so what is behind it wins.
    g.enable(g.POLYGON_OFFSET_FILL);
    g.polygonOffset(1, 2);
    const from = item => Math.hypot(...add(item.center, eye, -1));
    clear.sort((a, b) => from(b) - from(a)).forEach(item => {
      // The far side first, then the near one.
      g.cullFace(g.FRONT);
      if (item.paint[3] < 0.9) drawBody(item);
      g.cullFace(g.BACK);
      drawBody(item);
    });
    g.disable(g.POLYGON_OFFSET_FILL);
    g.depthMask(true);
    return { canvas, wide, high };
  }

  /** Words face the viewer and keep their size. Where they would cover each other, the farther one moves up. */
  drawLabels(ctx, poses, look) {
    const taken = [];
    const placed = poses.map(({ key, node, leaving, pose, glow }) => ({ node, leaving, pose, glow, at: this.spots.has(key) ? this.onScreen(this.spots.get(key)) : null })).filter(item => item.at);
    placed.sort((a, b) => a.at[2] - b.at[2]);
    for (const { node, leaving, pose, glow, at } of placed) {
      let rise = 0;
      for (const { shape, alpha } of pose.shapes) {
        if (shape.shape !== 'text') continue;
        ctx.font = `${shape.weight} ${shape.size}px Figtree, system-ui, sans-serif`;
        const wide = Math.max(...shape.lines.map(line => ctx.measureText(line).width)) / 2 + 5, high = shape.lines.length * shape.size * shape.leading;
        const box = () => [at[0] - wide, at[1] + shape.at[1] - rise, at[0] + wide, at[1] + shape.at[1] + high - rise];
        const overlap = () => taken.find(t => { const b = box(); return b[0] < t[2] && b[2] > t[0] && b[1] < t[3] && b[3] > t[1]; });
        for (let i = 0, other; i < 6 && (other = overlap()); i++) rise += box()[3] - other[1] + 1;
        taken.push(box());
        ctx.save();
        ctx.translate(at[0], at[1] - rise);
        ctx.globalAlpha = pose.alpha * alpha * Math.min(1, pose.drawn * 1.5 - 0.5 || 1);
        DRAW.text(ctx, glow ? { ...shape, fill: rgba(shape.fill).map((v, i) => lerp(v, color('amber')[i], glow)) } : shape);
        ctx.restore();
      }
      if (look.numbers > 0.01 && node.n && !leaving) drawNumber(ctx, { ...node, at: [at[0], at[1] - rise], area: [0, 0, 0, 0], shapes: [] }, look.numbers, 1);
    }
  }
}

/** From 0 to 1, for tubes and rings that are thin compared to the whole scene. */
function thinness({ thick, form, detail }, size) {
  const width = thick ?? (form === 'ring' ? detail : Infinity);
  return Math.min(0.8, Math.max(0, 1 - width / size / 0.03));
}

/** The lowest point of a body, relative to its centre. */
function lowest({ vertices }) {
  let low = Infinity;
  for (let i = 1; i < vertices.length; i += 6) low = Math.min(low, vertices[i]);
  return low;
}

/** Where the camera stands and which way it looks. `shift` moves the finished picture. */
function stand({ target, yaw, pitch, far, shift }) {
  const back = [Math.sin(yaw) * Math.cos(pitch), Math.sin(pitch), Math.cos(yaw) * Math.cos(pitch)];
  const right = [Math.cos(yaw), 0, -Math.sin(yaw)];
  return { eye: add(target, back, far), front: back.map(c => -c), right, up: cross(back, right), shift };
}

/** From space to the screen, column by column. */
function lens(camera, w, h) {
  const { eye, front, right, up, shift } = stand(camera);
  const f = 1 / Math.tan(FOV / 2), near = camera.far * 0.02, far = camera.far * 6 + 1;
  const [a, b] = [(near + far) / (near - far), (2 * near * far) / (near - far)];
  const rows = [
    [...right.map((c, i) => (c * f * h) / w + front[i] * shift[0]), (-dot(right, eye) * f * h) / w - dot(front, eye) * shift[0]],
    [...up.map((c, i) => c * f + front[i] * shift[1]), -dot(up, eye) * f - dot(front, eye) * shift[1]],
    [...front.map(c => -c * a), dot(front, eye) * a + b],
    [...front, -dot(front, eye)],
  ];
  return new Float32Array([0, 1, 2, 3].flatMap(column => rows.map(row => row[column])));
}

function project(m, [x, y, z]) {
  const at = row => m[row] * x + m[row + 4] * y + m[row + 8] * z + m[row + 12], w = at(3);
  return [at(0) / w, at(1) / w, w];
}

/** How far along a ray from `from` a body is struck, or nothing. */
function struck({ vertices: v, triangles }, from, way) {
  let nearest = 0;
  const corner = i => [v[i * 6], v[i * 6 + 1], v[i * 6 + 2]];
  for (let i = 0; i < triangles.length; i += 3) {
    const a = corner(triangles[i]), ab = add(corner(triangles[i + 1]), a, -1), ac = add(corner(triangles[i + 2]), a, -1);
    const p = cross(way, ac), det = dot(ab, p);
    if (Math.abs(det) < 1e-12) continue;
    const s = add(from, a, -1), u = dot(s, p) / det;
    if (u < 0 || u > 1) continue;
    const q = cross(s, ab), w = dot(way, q) / det, t = dot(ac, q) / det;
    if (w >= 0 && u + w <= 1 && t > 0 && (!nearest || t < nearest)) nearest = t;
  }
  return nearest;
}
