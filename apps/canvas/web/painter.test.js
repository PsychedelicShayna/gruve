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
