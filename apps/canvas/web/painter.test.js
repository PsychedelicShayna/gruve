// Run with `bun test web`.
import { expect, test } from 'bun:test';

// What the modules use of a browser.
globalThis.matchMedia = () => ({ matches: true });
globalThis.document = { documentElement: { style: { setProperty() {} }, dataset: {} } };
const { setTheme } = await import('./palette.js');
const { View } = await import('./painter.js');
setTheme('dark');

const dot = (part, x) => ({ key: `a ${part}`, thing: 'a', part, at: [x, 0], area: [-15, -15, 30, 30], shapes: [] });
const card = (thing, x) => ({ key: thing, thing, at: [x, 0], area: [-50, -20, 100, 40], shapes: [] });

function show(nodes, bounds = [-200, -100, 400, 200]) {
  const view = new View('s');
  view.update({ nodes, bounds }, 0);
  view.place([0, 0, 400, 200], 0);
  Object.assign(view.camera, { x: 0, y: 0, zoom: 1 });
  return view;
}

test('of points whose targets overlap, the nearest is meant', () => {
  const view = show([dot('one', 0), dot('two', 3), dot('three', 6)]);
  const at = x => view.hit(200 + x, 100)?.part;
  expect([at(0), at(3), at(6), at(-10), at(40)]).toEqual(['one', 'two', 'three', 'one', undefined]);
});

test('of things that lie on each other, the one on top is meant', () => {
  const view = show([card('below', 0), card('above', 40)]);
  expect(view.hit(200, 100).thing).toBe('above');
});

test('light goes with a thing that moves, and shows on the thinnest line', () => {
  const rects = [], strokes = [];
  const ctx = new Proxy({}, { get: (_, name) => ({ roundRect: (...at) => rects.push(at), stroke: () => strokes.push(1) })[name] || (() => {}), set: () => true });
  const filled = x => ({ ...card('a', x), shapes: [{ shape: 'rect', rect: [-50, -20, 100, 40], r: 4, fill: 'sky', stroke: 'canvas', width: 1 }] });
  const view = show([filled(0)]);
  // In the middle of its way, colours are numbers.
  view.update({ nodes: [filled(30)], bounds: [-200, -100, 400, 200] }, performance.now());
  Object.assign(view.actors.get('a'), { start: performance.now() - 1e8, length: 1e9 });
  view.light('a');
  view.draw(ctx, performance.now() + 200, 16, { numbers: 0, pixels: 1 });
  expect(rects.length).toBeGreaterThan(1);

  for (const [w, h] of [[100, 0], [0, 100], [10, 0]]) {
    [rects.length, strokes.length] = [0, 0];
    const points = [[-w / 2, -h / 2], [0, 0], [0, 0], [w / 2, h / 2]];
    const line = show([{ key: 'l', thing: 'l', traced: true, at: [0, 0], area: [-w / 2, -h / 2, w, h], shapes: [{ shape: 'curve', points, stroke: 'ink', width: 2, heads: [false, false] }] }]);
    line.light('l');
    line.draw(ctx, performance.now() + 200, 16, { numbers: 0, pixels: 1 });
    // The line itself is drawn once, and more often if it shines. What is short gets a lamp.
    expect(strokes.length > 1 || rects.some(([, , wide]) => wide >= 10)).toBe(true);
  }
});

test('a thing without a name can be meant by its number only', () => {
  const view = show([{ ...card('moon', 0), n: 1 }, { ...card('moon-ocean', 100), n: 2 }]);
  view.names = { moon: '' };
  expect(view.things().map(({ n, id }) => [n, id])).toEqual([[1, 'moon'], [2, '']]);
  // Also if it is called like something that every object has.
  const odd = show([{ ...card('constructor', 0), n: 1 }]);
  expect(odd.things()[0]).toMatchObject({ name: undefined, id: '' });
});

const path = (thing, corners, filled) => {
  const points = [corners[0]];
  corners.slice(1).forEach((end, i) => points.push(corners[i], end, end));
  const xs = corners.map(c => c[0]), ys = corners.map(c => c[1]), [x, y] = [Math.min(...xs), Math.min(...ys)];
  const shapes = [{ shape: 'curve', points, stroke: 'ink', width: 2, heads: [false, false] }];
  if (filled) shapes.unshift({ shape: 'blob', outlines: [points, ...filled], fill: 'sky' });
  return { key: thing, thing, traced: true, at: [0, 0], area: [x, y, Math.max(...xs) - x, Math.max(...ys) - y], shapes };
};
const square = r => [[-r, -r], [r, -r], [r, r], [-r, r], [-r, -r]];
const curve = corners => path('', corners).shapes[0].points;

test('a thin line can be hit without aiming well', () => {
  const view = show([path('line', [[0, 0], [100, 0]])]);
  const at = (x, y) => view.hit(200 + x, 100 + y)?.thing;
  expect([at(50, 0), at(50, 8), at(50, -8), at(50, 14), at(-20, 0)]).toEqual(['line', 'line', 'line', undefined, undefined]);
  view.camera.zoom = 0.1;
  expect([at(5, 8), at(5, 14)]).toEqual(['line', undefined]);
});

test('a large curve can be hit wherever it is drawn', () => {
  const at = (p, t) => [0, 1].map(k => (1 - t) ** 3 * p[0][k] + 3 * (1 - t) ** 2 * t * p[1][k] + 3 * (1 - t) * t * t * p[2][k] + t ** 3 * p[3][k]);
  const points = [[-600, 300], [-600, -300], [600, -300], [600, 300]];
  const node = path('arch', [[-600, 300], [600, 300]]);
  node.shapes[0].points = points;
  Object.assign(node, { area: [-600, -150, 1200, 450] });
  const view = show([node]);
  for (const zoom of [1, 3]) {
    view.camera.zoom = zoom;
    const missed = Array.from({ length: 101 }, (_, i) => at(points, i / 100)).filter(([x, y]) => !view.hit(200 + x * zoom, 100 + y * zoom));
    expect(missed).toEqual([]);
  }
});

test('what shows through a hole or an empty outline can be hit', () => {
  const at = (nodes, x, y = 0) => show(nodes).hit(200 + x, 100 + y)?.thing;
  const ring = path('ring', square(80), [curve(square(40))]), small = path('small', square(15), []);
  expect([at([small, ring], 0), at([small, ring], 60), at([ring], 0)]).toEqual(['small', 'ring', 'ring']);
  const frame = path('frame', square(80));
  expect([at([small, frame], 0), at([small, frame], 40), at([frame, small], 0)]).toEqual(['small', 'frame', 'small']);
  // Something filled hides what is behind it, also a line.
  const line = path('line', [[-90, 5], [90, 5]]), cover = path('cover', square(60), []);
  expect([at([line, cover], 0), at([cover, line], 0), at([line, cover], 85)]).toEqual(['cover', 'line', 'line']);
  // Also if a line of its own, its border or a scribble, is a little farther away than the hidden one.
  const hatched = { ...cover, shapes: [...cover.shapes, ...path('', [[-60, -4], [60, -4]]).shapes] };
  expect([at([line, hatched], 0, 4), at([line, cover], 55, 5), at([hatched, line], 0, 4)]).toEqual(['cover', 'cover', 'line']);
  // A hole belongs to what can be seen through it, even if that is bigger.
  const wide = path('wide', square(90), []);
  expect([at([wide, ring], 0), at([wide, ring], 60)]).toEqual(['wide', 'ring']);
});

test('a ring is drawn as long as any of it is in view', () => {
  const ring = { ...card('ring', 0), area: [300, -10, 60, 20], shapes: [{ shape: 'arc', inner: 140, outer: 220, from: 0, sweep: 6, fill: 'sky' }] };
  const view = show([ring]);
  let arcs = 0;
  const ctx = new Proxy({}, { get: (_, name) => (name === 'arc' ? () => arcs++ : () => {}), set: () => true });
  Object.assign(view, { free: true });
  Object.assign(view.camera, { zoom: 3 });
  view.aim = { ...view.camera };
  view.draw(ctx, 1e6, 16, { numbers: 0, pixels: 1 });
  expect(arcs).toBeGreaterThan(0);
});

test('a growing bar is meant only as far as it has grown', () => {
  for (const enter of ['reach', 'rise']) {
    const bar = long => ({ ...card('bar', 0), enter, area: enter === 'reach' ? [0, -10, long, 20] : [-10, -long, 20, long], shapes: [{ shape: 'rect', rect: enter === 'reach' ? [0, -10, long, 20] : [-10, -long, 20, long], r: 0, fill: 'sky' }] });
    const at = (view, far) => (enter === 'reach' ? view.hit(200 + far, 100) : view.hit(200, 100 - far))?.thing;
    const view = show([bar(100)]);
    // Halfway through a very long time, so that the clock of the test does not matter.
    Object.assign(view.actors.get('bar'), { start: performance.now() - 1e8, length: 1e9 });
    expect([enter, at(view, 20), at(view, 90)]).toEqual([enter, 'bar', undefined]);
    // From one value to another.
    const other = show([bar(20)]);
    other.update({ nodes: [bar(100)], bounds: [-200, -100, 400, 200] }, 0);
    Object.assign(other.actors.get('bar'), { start: performance.now() - 1e8, length: 1e9 });
    expect([enter, at(other, 20), at(other, 95)]).toEqual([enter, 'bar', undefined]);
  }
});

test('while a slice moves, it is meant where it is drawn', () => {
  const slice = from => ({ ...card('slice', 0), area: [0, 0, 1, 1], shapes: [{ shape: 'arc', inner: 40, outer: 60, from, sweep: 0.5, fill: 'sky' }] });
  const view = show([slice(0)]);
  view.update({ nodes: [slice(3)], bounds: [-200, -100, 400, 200] }, 0);
  Object.assign(view.actors.get('slice'), { start: performance.now(), length: 1e9 });
  const around = view => Array.from({ length: 64 }, (_, i) => {
    const angle = ((i + 0.5) / 64) * Math.PI * 2;
    return view.hit(200 + 50 * Math.sin(angle), 100 - 50 * Math.cos(angle))?.thing;
  });
  const before = around(show([slice(0)]));
  expect(before).toContain('slice');
  expect(around(view)).toEqual(before);

  // While it appears, only as much of it is there as has been drawn.
  const half = { ...slice(0), enter: 'draw', shapes: [{ ...slice(0).shapes[0], sweep: Math.PI }] };
  const count = part => {
    const view = show([half]), now = performance.now();
    Object.assign(view.actors.get('slice'), { from: null, start: now - part * 1e9, length: 1e9 });
    return around(view).filter(Boolean).length;
  };
  expect([count(-0.1), count(1)]).toEqual([0, 32]);
  expect(count(0.1)).toBeGreaterThan(5);
  expect(count(0.1)).toBeLessThan(20);
});

test('what has no shape of its own can be lit, and stays lit when it is lit again', () => {
  const view = show([dot('one', 0)]);
  let drawn = 0;
  const gradient = { addColorStop() {} };
  const ctx = new Proxy({}, { get: (_, name) => (name === 'fill' ? () => drawn++ : name.startsWith?.('create') ? () => gradient : () => {}), set: () => true });
  view.light('a one');
  view.lit.set('a one', performance.now() - 400);
  expect(view.glow('a one', performance.now())).toBe(1);
  view.light('a one');
  expect(view.glow('a one', performance.now())).toBeGreaterThan(0.9);
  view.draw(ctx, performance.now(), 16, { numbers: 0, pixels: 1 });
  expect(drawn).toBeGreaterThan(0);
});
