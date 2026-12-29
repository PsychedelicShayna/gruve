// Run with `bun test web`.
import { expect, test } from 'bun:test';

// What the view uses of a browser. There is no WebGL here, so nothing is lit, but everything is in its place.
globalThis.matchMedia = () => ({ matches: true });
globalThis.document = { documentElement: { style: { setProperty() {} }, dataset: {} }, createElement: () => ({ getContext: () => null }) };
const { setTheme } = await import('./palette.js');
const { MESHES, SpaceView, drawingSize, layers, project, shrink } = await import('./space.js');
setTheme('dark');

const written = [];
const ctx = new Proxy({}, { get: (_, name) => (name === 'measureText' ? text => ({ width: text.length * 9 }) : (...args) => { if (name === 'fillText') written.push(args[0]); }), set: () => true });
const solid = (form, center, size, more) => ({ shape: 'solid', form, center, size: [size, size, size].flat().slice(0, 3), axis: 1, detail: 1, fill: 'sky', ...more });
const words = (text, y = -28) => ({ shape: 'text', at: [0, y], lines: [text], size: 17, weight: 600, leading: 1.2, font: 'body', align: 'center', fill: 'ink' });

/** A finished picture of these things, each `[id, shape, spot, text shape]`, in a window of 800 by 600. */
function show(things, look = {}) {
  const view = new SpaceView('s'), low = [Infinity, Infinity, Infinity], high = low.map(v => -v);
  const nodes = things.map(([key, shape, , text], i) => ({ key, thing: key, n: i + 1, at: [0, 0], area: [0, 0, 0, 0], enter: 'pop', shapes: [shape, text].filter(Boolean) }));
  for (const [, { center, size, points }] of things) for (const p of points || [center]) p.forEach((v, i) => {
    low[i] = Math.min(low[i], v - (size?.[i] ?? 0) / 2);
    high[i] = Math.max(high[i], v + (size?.[i] ?? 0) / 2);
  });
  const spots = things.map(([, { center, size, points }, spot]) => spot || (center ? [center[0], center[1] + size[1] / 2, center[2]] : points[0]));
  view.update({ nodes, bounds: [0, 0, 0, 0], space: { low, high, view: [0, 0], turn: false, spots } }, 0);
  view.place([0, 0, 800, 600], 0);
  view.draw(ctx, 5000, 16, { numbers: 0, pixels: 1, ...look });
  return view;
}
const under = (view, point) => { const [x, y] = view.onScreen(point); return view.hit(x, y)?.key; };

test('every side of every body faces outwards', () => {
  const shapes = [0, 1, 2].flatMap(axis => [
    solid('cylinder', [0, 0, 0], [2, 3, 2], { axis }), solid('cylinder', [0, 0, 0], [2, 3, 2], { axis, detail: 0 }), solid('cylinder', [0, 0, 0], [2, 3, 2], { axis, detail: 5 }),
    solid('ring', [0, 0, 0], 3, { axis, detail: 0.5 }), solid('ball', [0, 0, 0], [1, 2, 3]), solid('box', [0, 0, 0], [1, 2, 3]),
  ]);
  for (const heads of [[false, false], [true, false], [true, true]]) for (const to of [[0, 5, 0], [5, 0, 0], [1, -2, 3]]) shapes.push({ shape: 'tube', points: [[0, 0, 0], to], thick: 0.4, closed: false, heads });
  shapes.push({ shape: 'tube', points: [[0, 0, 0], [3, 0, 0], [0, 3, 0]], thick: 0.4, closed: true, heads: [false, false] });
  for (const shape of shapes) {
    const { vertices: v, triangles } = MESHES[shape.shape](shape);
    let volume = 0;
    for (let i = 0; i < triangles.length; i += 3) {
      const [a, b, c] = [0, 1, 2].map(k => [0, 1, 2].map(x => v[triangles[i + k] * 6 + x]));
      volume += a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0]);
    }
    expect(volume, JSON.stringify(shape)).toBeGreaterThan(0.1);
    // From a point in the middle of a closed body every triangle is seen from behind. A hole or a bend has no such point.
    if (shape.form !== 'ring' && !shape.closed) for (let i = 0; i < triangles.length; i += 3) {
      const [a, b, c] = [0, 1, 2].map(k => [0, 1, 2].map(x => v[triangles[i + k] * 6 + x]));
      const n = [0, 1, 2].map(x => v[triangles[i] * 6 + 3 + x] + v[triangles[i + 1] * 6 + 3 + x] + v[triangles[i + 2] * 6 + 3 + x]);
      const [p, q] = [b.map((x, k) => x - a[k]), c.map((x, k) => x - a[k])];
      expect((p[1] * q[2] - p[2] * q[1]) * n[0] + (p[2] * q[0] - p[0] * q[2]) * n[1] + (p[0] * q[1] - p[1] * q[0]) * n[2]).toBeGreaterThan(-1e-9);
    }
  }
});

test('the box around a cylinder holds its wider end', () => {
  for (const detail of [0, 0.5, 1, 5]) {
    const { half } = MESHES.solid(solid('cylinder', [0, 0, 0], [4, 1, 4], { detail }));
    [2, 0.5, 2].forEach((h, i) => expect(half[i]).toBeCloseTo(h, 2));
  }
});

test('small things keep their form far from the origin', () => {
  for (const at of [[-999998, -999998, -999998], [999999, 999999, 999999]]) {
    const view = show([['a', solid('box', at, 0.0001)]]);
    const [left, right] = [-1, 1].map(side => view.onScreen([at[0] + side * 0.00005, at[1], at[2]])[0]);
    expect(right - left).toBeGreaterThan(150);
    expect(under(view, at)).toBe('a');
  }
});

test('what is painted can be picked, also while it changes', () => {
  const view = show([['a', solid('ball', [0, 0, 0], 2)], ['b', solid('ball', [6, 0, 0], 2)]]);
  const [node] = [...view.actors.values()].map(actor => actor.node);
  view.actors.get('a').from = view.actors.get('a').pose(5000);
  Object.assign(view.actors.get('a'), { node: { ...node, shapes: [{ ...node.shapes[0], fill: 'coral' }] }, start: 5000, length: 500 });
  view.draw(ctx, 5200, 16, { numbers: 0, pixels: 1 });
  expect([under(view, [0, 0, 0]), under(view, [6, 0, 0]), under(view, [3, 0, 0])]).toEqual(['a', 'b', undefined]);
});

test('a label can be picked wherever it is drawn', () => {
  const view = show([['desk', solid('box', [0, 0, 0], [6, 1, 3]), [0, -0.5, 1.5], words('Desk', 6)]]);
  const [x, y] = view.onScreen([0, -0.5, 1.5]);
  expect(view.hit(x, y + 16)?.key).toBe('desk');
  expect(view.hit(x, y + 60)).toBeNull();
});

test('a thin rod can be picked from beside it', () => {
  const view = show([['rod', { shape: 'tube', points: [[-5, 0, 0], [5, 0, 0]], thick: 0.01, closed: false, heads: [false, false], fill: 'ink' }]]);
  const [x, y] = view.onScreen([0, 0, 0]);
  expect([view.hit(x, y + 8)?.key, view.hit(x, y + 25)?.key]).toEqual(['rod', undefined]);
});

test('through glass you pick what is inside, but not what is behind', () => {
  const glass = { fill: 'sky/30' };
  const view = show([['wall', solid('box', [0, 0, -5], [9, 9, 1])], ['dome', solid('ball', [0, 0, 0], 4, glass)], ['core', solid('ball', [0, 0, 0], 1)], ['vase', solid('ball', [3.5, 0, 0], 2, glass)]]);
  expect([under(view, [0, 0, 0]), under(view, [1.2, 0, 0]), under(view, [3.5, 0, 0])]).toEqual(['core', 'dome', 'vase']);
});

test('the camera never goes into something solid', () => {
  const view = show([['a', solid('ball', [0, 0, 0], 1)]]);
  for (let i = 0; i < 40; i++) view.zoom(1.5);
  view.draw(ctx, 6000, 16, { numbers: 0, pixels: 1 });
  expect(view.seen.far).toBeGreaterThan(0.5);
  expect(view.seen.far).toBeLessThan(0.6);
  // One step back is visible at once.
  view.zoom(1 / 1.5);
  expect(view.aim.far).toBeGreaterThan(0.7);
  // What appears around the camera pushes it out as well.
  const inside = show([['a', solid('box', [0, 0, 0], 1)], ['b', solid('box', [9, 0, 0], 1)]]);
  Object.assign(inside.camera, { far: 0.1 }); Object.assign(inside.aim, { far: 0.1, target: [0, 0, 0] });
  inside.draw(ctx, 6000, 16, { numbers: 0, pixels: 1 });
  expect(inside.seen.far).toBeGreaterThan(0.5);
});

test('nested glass is layered from the back to the front, whatever its order', () => {
  const view = show([['small', solid('ball', [0, 0, 0], 2, { fill: 'coral/30' })], ['big', solid('ball', [0, 0, 0], 4, { fill: 'sky/30' })]]);
  const order = items => layers(items, [0, 0, -1]).map(({ item, front }) => `${item.key} ${front ? 'front' : 'back'}`);
  const right = ['big back', 'small back', 'small front', 'big front'];
  expect(order(view.bodies)).toEqual(right);
  expect(order([...view.bodies].reverse())).toEqual(right);
});

test('every number stays readable', () => {
  const view = show([['a', solid('ball', [0, 0, 0], 3), [0, 1.5, 0]], ['b', solid('ball', [0, 1, 0], 1), [0, 1.5, 0]], ['c', solid('ball', [0, 0, 0], 3), [0, 1.5, 0], words('Core')]], { numbers: 1 });
  const boxes = view.words.map(({ box }) => box);
  expect(boxes.length).toBe(4);
  boxes.forEach((a, i) => boxes.slice(i + 1).forEach(b => expect(a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]).toBe(false)));
});

test('without WebGL it says so', () => {
  written.length = 0;
  show([['a', solid('ball', [0, 0, 0], 1)]]);
  expect(written.join(' ')).toContain('WebGL');
});

test('a flat point lands where a camera would see it', () => {
  const view = show([['a', solid('ball', [0, 0, 0], 2)]]);
  const [x, y, away] = project(view.see, view.seen.target);
  expect([x, y, away].every(Number.isFinite)).toBe(true);
  expect(away).toBeCloseTo(view.seen.far);
});

const rod = (from, to, thick, more) => ({ shape: 'tube', points: [from, to], thick, closed: false, heads: [false, false], fill: 'ink', ...more });
const look = { numbers: 0, pixels: 1 };
/** The same scene again, or another one of these things, as a message of the server brings it. */
function again(view, now, change = node => node) {
  const nodes = [...view.actors.values()].map(({ node }) => change(node));
  view.update({ nodes, bounds: [0, 0, 0, 0], space: { ...view.space, spots: nodes.map(node => node.spot) } }, now);
}

test('all of every body is in the frame', () => {
  const helix = Array.from({ length: 20 }, (_, i) => [Math.cos(i), i / 6, Math.sin(i)]);
  for (const shape of [
    rod([0, 0, -5], [0, 0, 5], 1), rod([0, 0, -5], [0, 0, 5], 0.18), rod([0, -5, 0], [0, 5, 0], 2, { heads: [true, true] }), rod([-3, 0, -3], [3, 2, 3], 1, { heads: [false, true] }),
    { ...rod(0, 0, 0.8), points: helix }, { ...rod(0, 0, 0.5), points: [[0, 0, 0], [4, 0, 0], [0, 4, 4]], closed: true }, solid('cylinder', [0, 0, 0], [1, 1, 9], { axis: 2, detail: 3 }), solid('box', [0, 0, 0], [1, 1, 12]),
  ]) {
    const view = show([['a', shape]]);
    view.place([0, 0, 800, 600], 60);
    view.draw(ctx, 6000, 16, look);
    const [{ mesh: { vertices: v }, center }] = view.bodies;
    for (let i = 0; i < v.length; i += 6) {
      const [x, y] = view.onScreen([0, 1, 2].map(k => center[k] + v[i + k]));
      if (!(x >= 0 && x <= 800 && y >= 0 && y <= 540)) throw new Error(`${JSON.stringify(shape)} reaches ${x}, ${y}`);
    }
  }
});

test('labels go along with their things', () => {
  const view = show([['a', solid('ball', [0, 0, 0], 2), null, words('A')], ['b', solid('ball', [5, 0, 0], 2), null, words('B')]]);
  const to = { a: 5, b: 0 }, over = () => view.bodies.map(({ key, center }) => {
    const { box: [left, , right] } = view.words.find(({ node }) => node.key === key);
    return Math.abs((left + right) / 2 - view.onScreen([center[0], center[1] + 1, center[2]])[0]);
  });
  // Movement is off in these tests, so this one is started by hand.
  for (const actor of view.actors.values()) {
    const { node } = actor, x = to[node.key];
    Object.assign(actor, { from: actor.pose(6000), node: { ...node, spot: [x, 1, 0], shapes: [{ ...node.shapes[0], center: [x, 0, 0] }, node.shapes[1]] }, start: 6000, length: 500 });
  }
  for (const now of [6001, 6200, 6400, 6600]) {
    view.draw(ctx, now, 16, look);
    over().forEach(away => expect(away).toBeLessThan(1));
  }
  expect(view.bodies.map(({ center }) => center[0])).toEqual([5, 0]);
});

test('of two thin rods the nearer one is meant, and only as far as it is drawn', () => {
  const [low, high] = [rod([-5, 0, 0], [5, 0, 0], 0.01), rod([-5, 0.15, 0], [5, 0.15, 0], 0.01)];
  for (const order of [[['low', low], ['high', high]], [['high', high], ['low', low]]]) {
    const view = show(order), [x, y] = view.onScreen([0, 0.15, 0]);
    expect([view.hit(x, y - 2)?.key, view.hit(x, y + 2)?.key]).toEqual(['high', 'high']);
    expect(view.hit(x, view.onScreen([0, 0, 0])[1] + 2)?.key).toBe('low');
  }
  for (const thick of [0.01, 0.6]) for (const heads of [[false, false], [true, true]]) {
    const view = show([['a', rod([-5, 0, 0], [5, 0, 0], thick, { heads })]]), [body] = view.bodies;
    body.part = 0.4;
    const at = x => { const [sx, sy] = view.onScreen([x, 0, 0]); return view.hit(sx, sy)?.key; };
    expect([thick, heads, at(-4), at(3.5)]).toEqual([thick, heads, 'a', undefined]);
  }
});

test('a scene that turns goes on turning when something is said about it', () => {
  const view = show([['a', solid('box', [0, 0, 0], [4, 1, 1])]]);
  view.space.turn = true;
  // It turned several times, which only happens where movement is not turned off.
  Object.assign(view, { turning: true });
  view.aim.yaw = view.camera.yaw = 20;
  again(view, 7000);
  expect([view.aim.yaw, view.camera.yaw]).toEqual([20, 20]);
  // Asked for another side, it takes the short way there.
  view.space.view = [1, 0];
  again(view, 8000);
  expect(view.aim.yaw).toBe(1);
  expect(Math.abs(view.camera.yaw - 1)).toBeLessThanOrEqual(Math.PI);
});

test('asked to turn, a scene that was turned by hand begins to', () => {
  const view = show([['a', solid('box', [0, 0, 0], [4, 1, 1])]]);
  view.free = true;
  view.aim.yaw = view.camera.yaw = 2;
  const turn = space => ({ ...space, turn: true });
  view.update({ nodes: [], bounds: [0, 0, 0, 0], space: turn(view.space) }, 7000);
  expect([view.free, view.turning]).toEqual([false, true]);
  // Turned by hand after that, it stays as it is, whatever else changes.
  view.free = true;
  view.update({ nodes: [], bounds: [0, 0, 0, 0], space: turn(view.space) }, 8000);
  expect(view.free).toBe(true);
});

test('asked again for what it is set to, a scene that was turned by hand does it', () => {
  const view = show([['a', solid('box', [0, 0, 0], [4, 1, 1])]]);
  view.space.turn = true;
  view.pan(100, 0);
  const { yaw } = view.aim;
  view.aimed({ side: false });
  expect([view.free, view.turning, view.aim.yaw]).toEqual([false, true, yaw]);
  view.pan(100, 0);
  view.aimed({ side: true });
  expect([view.free, view.turning, view.aim.yaw]).toEqual([false, false, view.space.view[0]]);
});

test('glass inside other glass is layered by what it is, not by the box around it', () => {
  const glass = { fill: 'sky/30' };
  const view = show([['outer', solid('ball', [0, 0, 0], 4, glass)], ['inner', solid('cylinder', [0, 0, 0], [3.6, 1, 3.6], glass)]]);
  for (const way of [[0, 0, -1], [-0.48, -0.41, -0.78], [0.7, -0.1, 0.7], [0, -1, 0]]) {
    expect(layers(view.bodies, way).map(({ item, front }) => `${item.key} ${front}`)).toEqual(['outer false', 'inner false', 'inner true', 'outer true']);
  }
});

test('the camera does not stop inside a thin wall', () => {
  const view = show([['front', solid('box', [0, 0, 2], [3, 3, 0.02])], ['back', solid('box', [0, 0, -2], [3, 3, 0.02])]]);
  for (let far = 0.3; far < 6; far *= 1.003) {
    const at = view.outside({ ...view.aim, target: [0, 0, 0], yaw: 0, pitch: 0, far });
    // From the eye to where the picture begins, there is no wall.
    expect(at * 0.99 > 2.01 || at < 1.99, `${far} ${at}`).toBe(true);
  }
});

test('labels in a crowd find a place each', () => {
  const view = show(Array.from({ length: 24 }, (_, i) => [`r${i}`, solid('ring', [0, 0, 0], [6 + i / 9, 0.02, 6 + i / 9], { detail: 0.02 }), [0, 0, 3], words(`Orbit ${i}`)]));
  const boxes = view.words.map(({ box }) => box);
  expect(boxes.length).toBe(24);
  boxes.forEach((a, i) => boxes.slice(i + 1).forEach(b => expect(a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]).toBe(false)));
});

test('a course that turns back on itself keeps its form', () => {
  const { half } = MESHES.tube({ ...rod(0, 0, 0.4), points: [[0, 0, 0], [4, 0, 0], [0, 0, 0]] });
  expect(half[1]).toBeGreaterThan(0.19);
  expect(half[2]).toBeGreaterThan(0.19);
});

test('a label at the side of the frame moves in, and one whose thing leaves the frame goes along', () => {
  const view = show([['in', solid('ball', [-10, 0, 0], 1), null, words('Primary heat exchanger inlet')], ['out', solid('ball', [10, 0, 0], 1), null, words('Primary heat exchanger outlet')]]);
  const boxes = () => view.words.map(({ box }) => box);
  expect(boxes().length).toBe(2);
  for (const [left, , right] of boxes()) expect(left >= 0 && right <= 800, `${left} ${right}`).toBe(true);
  view.camera.shift = view.aim.shift = [2, 0];
  view.draw(ctx, 6000, 16, look);
  expect(Math.max(...boxes().map(([, , right]) => right))).toBeGreaterThan(800);
});

test('a label that is renamed stays where it is', () => {
  const view = show([['a', solid('ball', [0, 0, 0], 2), null, words('Before')]]), [actor] = view.actors.values(), { node } = actor;
  Object.assign(actor, { from: actor.pose(6000), node: { ...node, shapes: [node.shapes[0], words('After')] }, start: 6000, length: 500 });
  const tops = [];
  for (const now of [6050, 6250, 6450, 6600]) {
    view.draw(ctx, now, 16, look);
    tops.push(...view.words.map(({ box }) => box[1]));
  }
  expect(tops.length).toBeGreaterThan(4);
  for (const top of tops) expect(top).toBeCloseTo(tops.at(-1), 3);
});

test('the label of a line that is being drawn comes slowly', () => {
  const seen = [], shown = [], plain = {}, paper = new Proxy(plain, {
    get: (_, name) => (name === 'fillText' ? () => seen.push(plain.globalAlpha) : name === 'measureText' ? () => ({ width: 40 }) : () => {}),
    // As a browser does it, an impossible value changes nothing.
    set: (_, name, value) => { if (name === 'globalAlpha' && value >= 0 && value <= 1) plain.globalAlpha = value; return true; },
  });
  const view = show([['a', rod([0, 0, 0], [5, 0, 0], 0.1), null, words('Way')]]), [actor] = view.actors.values(), pose = actor.pose(6000);
  for (const drawn of [0, 0.2, 1 / 3, 0.6, 1]) {
    actor.pose = () => ({ ...pose, drawn });
    plain.globalAlpha = 1;
    view.draw(paper, 6000, 16, look);
    shown.push(Math.round(seen.at(-1) * 10) / 10);
  }
  expect(shown).toEqual([0, 0, 0, 0.4, 1]);
});

test('what is too near to be drawn is not picked from beside it either', () => {
  const view = show([['a', rod([-5, 0, 0], [5, 0, 0], 0.0001)]]);
  view.free = true;
  // The eye looks over the rod, which is always at the same place on the screen, but the second time too near to be drawn.
  for (const [deep, found] of [[0.02, 'a'], [0.005, undefined]]) {
    Object.assign(view.aim, { target: [0, deep / 10, deep - 1], yaw: 0, pitch: 0, far: 1, shift: [0, 0] });
    Object.assign(view.camera, view.aim);
    view.draw(ctx, 6000, 16, look);
    expect(view.hit(400, 300 + 300 * 0.1 / Math.tan(0.31))?.key).toBe(found);
  }
});

test('a scene that turns stays in a wide frame all the way round', () => {
  const view = show([['a', rod([-5, 0, -1], [5, 0, 1], 0.04)]]);
  view.space.turn = true;
  view.place([0, 0, 3440, 1440], 222);
  view.fit();
  for (let yaw = 0; yaw < 6.3; yaw += 0.02) {
    Object.assign(view.camera, view.aim, { yaw });
    view.aim.yaw = yaw;
    view.draw(ctx, 9000, 0, look);
    for (const end of [[-5, 0, -1], [5, 0, 1]]) {
      const [x] = view.onScreen(end);
      expect(x >= 0 && x <= 3440, `${yaw} ${x}`).toBe(true);
    }
  }
});

test('the place where bodies are drawn is as small again after a picture much larger than the window', () => {
  // A stand-in for WebGL that takes every call, and a canvas that remembers how large it is.
  const page = document.createElement, heard = {};
  const g = new Proxy({}, { get: (_, name) => (name === 'getProgramParameter' ? () => 1 : () => ({})) });
  const canvas = { width: 300, height: 150, getContext: () => g, addEventListener: (name, act) => { heard[name] = act; } };
  document.createElement = () => canvas;
  try {
    expect(drawingSize()).toBe(null);
    const view = show([['a', solid('box', [0, 1, 0], 2)]]);
    expect(drawingSize()).toEqual([800, 600]);
    // An export in 4K draws the same scene on the same place, sixteen times as large.
    const before = drawingSize();
    view.place([0, 0, 1600, 900], 0);
    view.draw(ctx, 9000, 16, { numbers: 0, pixels: 2.4 });
    expect(drawingSize()).toEqual([3840, 2160]);
    shrink(before);
    expect(drawingSize()).toEqual([800, 600]);
    // It is never made larger, and with no size to go back to it is as small as a new one.
    shrink([5000, 5000]);
    expect(drawingSize()).toEqual([800, 600]);
    shrink(null);
    expect(drawingSize()).toEqual([300, 150]);
    view.close();
  } finally {
    // The next view finds no WebGL again, as everywhere else in these tests.
    heard.webglcontextlost?.();
    document.createElement = page;
  }
});
