// Run with `bun test web`.
import { expect, test } from 'bun:test';

// What the view uses of a browser. There is no WebGL here, so nothing is lit, but everything is in its place.
globalThis.matchMedia = () => ({ matches: true });
globalThis.document = { documentElement: { style: { setProperty() {} }, dataset: {} }, createElement: () => ({ getContext: () => null }) };
const { setTheme } = await import('./palette.js');
const { MESHES, SpaceView, layers, project } = await import('./space.js');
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
  const order = items => layers(items, [0, 0, 20]).map(({ item, front }) => `${item.key} ${front ? 'front' : 'back'}`);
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
