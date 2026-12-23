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
