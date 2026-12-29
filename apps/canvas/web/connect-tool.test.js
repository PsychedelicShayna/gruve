// Run with `bun test web`.
import { expect, test } from 'bun:test';

// What the modules use of a browser.
globalThis.matchMedia = () => ({ matches: true });
globalThis.document = { documentElement: { style: { setProperty() {} }, dataset: {} } };
const { setTheme } = await import('./palette.js');
const { View } = await import('./painter.js');
const { Tools } = await import('./tools.js');
const { connectTool, meant, edge, REACH } = await import('./connect-tool.js');
setTheme('dark');

const card = (thing, x, y = 0) => ({ key: thing, thing, drag: true, at: [x, y], area: [-50, -20, 100, 40], shapes: [{ shape: 'rect' }] });
const line = (thing, x) => ({ key: thing, thing, drag: false, at: [x, 0], area: [-22, -15, 44, 30], shapes: [{ shape: 'curve' }] });
const group = (thing, x, y, w, h) => ({ key: thing, thing, drag: false, at: [x, y], area: [-w / 2, -h / 2, w, h], shapes: [{ shape: 'rect' }] });

/** A view of 800 by 400 with the surface's origin in its middle, at natural size. */
function show(nodes, module = 'board') {
  const view = new View('s');
  view.update({ nodes, bounds: [-400, -200, 800, 400] }, 0);
  view.place([0, 0, 800, 400], 0);
  Object.assign(view.camera, { x: 0, y: 0, zoom: 1 });
  Object.assign(view, { module, panned: [], pan(dx, dy) { this.panned.push([dx, dy]); } });
  return view;
}

/** Two cards with a line between them: `a` around [200, 200] on the screen and `b` around [600, 200]. */
const pair = () => [line('a-b', 0), card('a', -200), card('b', 200)];

function page(nodes = pair(), module) {
  const view = show(nodes, module), saved = [], said = [];
  const tools = new Tools({ viewAt: () => view });
  let answer = '';
  tools.register('move', {});
  tools.register('connect', connectTool({ save: async edit => { saved.push(edit); return answer; }, say: text => said.push(text), views: () => [view] }));
  const at = (x, y) => ({ clientX: x, clientY: y, pointerId: 1, button: 0 });
  const drag = (from, ...to) => {
    tools.down(at(...from));
    for (const step of to) tools.move(at(...step));
    tools.up(at(...to.at(-1)));
  };
  const click = (x, y) => { tools.down(at(x, y)); tools.up(at(x, y)); };
  return { tools, view, saved, said, at, drag, click, fails: text => { answer = text; } };
}

test('a drag from one thing to another makes one link between them', () => {
  const { tools, saved, drag } = page();
  expect(tools.activate('connect')).toBe(true);
  drag([200, 200], [300, 210], [600, 195]);
  expect(saved).toEqual([{ kind: 'link', surface: 's', from: 'a', to: 'b' }]);
  expect(tools.active).toBe('connect');
});

test('neither end has to be hit exactly: near enough is meant', () => {
  const { tools, saved, drag } = page();
  tools.activate('connect');
  // Just left of `a`, to just below `b`.
  drag([150 - REACH + 4, 200], [400, 300], [600, 220 + REACH - 4]);
  expect(saved).toEqual([{ kind: 'link', surface: 's', from: 'a', to: 'b' }]);
});

test('two clicks do the same without any drag, and a trembling hand still clicks', () => {
  const { tools, saved, at, click } = page();
  tools.activate('connect');
  click(600, 200);
  expect(saved).toEqual([]);
  tools.move(at(400, 250));
  tools.down(at(200, 200));
  tools.move(at(203, 202));
  tools.up(at(203, 202));
  expect(saved).toEqual([{ kind: 'link', surface: 's', from: 'b', to: 'a' }]);
});

test('letting go over nothing, or clicking nothing or the first thing again, makes no link and starts over', () => {
  const { tools, saved, drag, click } = page();
  tools.activate('connect');
  drag([200, 200], [400, 60]);
  click(200, 200);
  click(400, 60);
  click(200, 200);
  click(200, 200);
  expect(saved).toEqual([]);
  click(200, 200);
  click(600, 200);
  expect(saved).toEqual([{ kind: 'link', surface: 's', from: 'a', to: 'b' }]);
});

test('a link is no end for another link, and a drag that begins on nothing moves the view', () => {
  const { tools, view, saved, drag } = page();
  tools.activate('connect');
  drag([400, 200], [600, 200]);
  drag([200, 200], [300, 200], [400, 200]);
  drag([400, 60], [420, 60], [425, 70]);
  expect(saved).toEqual([]);
  // The first of them began on the line, which is nothing to this tool.
  expect(view.panned).toEqual([[200, 0], [20, 0], [5, 10]]);
});

test('a thing is not linked to the group it lies in, but to another group', () => {
  const nodes = [group('g', -200, 0, 300, 200), group('h', 200, 0, 160, 120), card('a', -200)];
  expect(meant(show(nodes), [120, 130])?.key).toBe('g');
  expect(meant(show(nodes), [200, 200])?.key).toBe('a');
  const { tools, saved, drag } = page(nodes);
  tools.activate('connect');
  drag([200, 200], [120, 130]);
  drag([200, 200], [600, 200]);
  expect(saved).toEqual([{ kind: 'link', surface: 's', from: 'a', to: 'h' }]);
});

test('beside a thing in a group the thing is meant, not the group, and the empty part of the group is the group', () => {
  // `a` and `b` lie in `g`, and `c` in `h`.
  const nodes = [group('g', -200, 0, 380, 300), group('h', 250, 0, 200, 200), card('a', -280), card('b', -120), card('c', 250)];
  expect(meant(show(nodes), [120, 228])?.key).toBe('a');
  expect(meant(show(nodes), [200, 100])?.key).toBe('g');
  const { tools, saved, drag } = page(nodes);
  tools.activate('connect');
  // From just below `a` to just below its neighbour, and then to just below `c` in the other group.
  drag([120, 224], [200, 260], [280, 224]);
  drag([120, 224], [400, 260], [650, 224]);
  expect(saved).toEqual([{ kind: 'link', surface: 's', from: 'a', to: 'b' }, { kind: 'link', surface: 's', from: 'a', to: 'c' }]);
});

test('after a first click, a drag from another thing begins there, and a drag from nothing moves the view and keeps the first', () => {
  const nodes = [card('a', -200), card('b', 200), card('c', 0, 120)];
  const { tools, view, saved, drag, click } = page(nodes);
  tools.activate('connect');
  click(200, 200);
  drag([600, 200], [500, 260], [400, 320]);
  expect(saved.splice(0)).toEqual([{ kind: 'link', surface: 's', from: 'b', to: 'c' }]);
  click(200, 200);
  drag([400, 60], [430, 60]);
  expect(view.panned).toEqual([[30, 0]]);
  click(600, 200);
  expect(saved.splice(0)).toEqual([{ kind: 'link', surface: 's', from: 'a', to: 'b' }]);
  // The first thing itself can still be dragged from.
  click(200, 200);
  drag([200, 200], [300, 260], [400, 320]);
  expect(saved).toEqual([{ kind: 'link', surface: 's', from: 'a', to: 'c' }]);
});

test('a second click means the thing that was pressed, also when the hand trembles on to its neighbour or the thing goes', () => {
  // `b` and `c` lie side by side: between them, the nearer one is meant.
  const nodes = [card('a', -200), card('b', 100), card('c', 220)];
  const { tools, view, saved, at, click } = page(nodes);
  tools.activate('connect');
  click(200, 200);
  tools.down(at(558, 200));
  tools.move(at(562, 200));
  tools.up(at(562, 200));
  expect(saved.splice(0)).toEqual([{ kind: 'link', surface: 's', from: 'a', to: 'b' }]);
  click(200, 200);
  tools.down(at(558, 200));
  view.update({ nodes: [nodes[0], nodes[2]], bounds: [-400, -200, 800, 400] }, 0);
  tools.up(at(558, 200));
  expect(saved).toEqual([]);
});

test('a drag draws no link with another button, to a thing outside of the frame, or after its first thing has gone', () => {
  const { tools, view, saved, at, drag, click } = page();
  tools.activate('connect');
  tools.down({ ...at(200, 200), button: 1 });
  tools.move({ ...at(600, 200), button: 1 });
  tools.up({ ...at(600, 200), button: 1 });
  expect([saved, view.panned.splice(0)]).toEqual([[], [[400, 0]]]);
  // The view now shows only its left half, and `b` lies beyond it.
  view.frame = [0, 0, 400, 400];
  view.camera.x = 200;
  drag([200, 200], [400, 200], [600, 200]);
  expect(saved).toEqual([]);
  view.frame = [0, 0, 800, 400];
  view.camera.x = 0;
  tools.down(at(200, 200));
  tools.move(at(550, 200));
  view.update({ nodes: [card('b', 200)], bounds: [-400, -200, 800, 400] }, 0);
  tools.move(at(552, 200));
  tools.up(at(600, 200));
  expect([saved, view.panned]).toEqual([[], []]);
  // A second gesture that the browser cuts short forgets the first thing, too.
  click(600, 200);
  tools.down(at(600, 200));
  tools.cancel(at(600, 200));
  view.update({ nodes: pair(), bounds: [-400, -200, 800, 400] }, 0);
  click(200, 200);
  expect(saved).toEqual([]);
});

test('the gesture that is cut short and the tool that is left forget the first thing', () => {
  const { tools, saved, at, click } = page();
  tools.activate('connect');
  tools.down(at(200, 200));
  tools.move(at(400, 200));
  tools.cancel(at(600, 200));
  click(600, 200);
  tools.activate();
  tools.activate('connect');
  click(200, 200);
  expect(saved).toEqual([]);
});

test('a first thing that has gone meanwhile is forgotten', () => {
  const { tools, view, saved, click } = page();
  tools.activate('connect');
  click(200, 200);
  view.update({ nodes: [card('b', 200)], bounds: [-400, -200, 800, 400] }, 0);
  click(600, 200);
  expect(saved).toEqual([]);
});

test('a thing that the frame hides altogether is not meant, and the right edge of a frame is the neighbour\'s', () => {
  // `c` begins ten pixels beyond the right edge of the frame: within reach of a pointer at the edge, but unseen.
  const { tools, view, saved, drag } = page([card('a', -200), card('c', 460)]);
  tools.activate('connect');
  drag([200, 200], [500, 200], [795, 200]);
  expect(saved).toEqual([]);
  // `d` shows by ten pixels, and so it keeps its generous reach; on the edge itself the pointer is in the next view.
  view.update({ nodes: [card('a', -200), card('d', 440)], bounds: [-400, -200, 800, 400] }, 0);
  drag([200, 200], [500, 200], [800, 200]);
  expect(saved).toEqual([]);
  drag([200, 200], [500, 200], [780, 200]);
  expect(saved).toEqual([{ kind: 'link', surface: 's', from: 'a', to: 'd' }]);
});

test('a thing that became a link under its name in the meantime is no end any more', () => {
  const { tools, view, saved, at, click } = page();
  const turned = () => view.update({ nodes: [card('a', -200), line('b', 200)], bounds: [-400, -200, 800, 400] }, 0);
  tools.activate('connect');
  click(200, 200);
  tools.down(at(600, 200));
  turned();
  tools.up(at(600, 200));
  expect(saved).toEqual([]);
  // The first thing, too.
  view.update({ nodes: pair(), bounds: [-400, -200, 800, 400] }, 0);
  click(600, 200);
  turned();
  click(200, 200);
  expect(saved).toEqual([]);
});

test('another button keeps the first thing, however little it moves', () => {
  const { tools, saved, at, click } = page();
  tools.activate('connect');
  click(200, 200);
  tools.down({ ...at(400, 100), button: 1 });
  tools.move({ ...at(403, 100), button: 1 });
  tools.up({ ...at(403, 100), button: 1 });
  click(600, 200);
  expect(saved).toEqual([{ kind: 'link', surface: 's', from: 'a', to: 'b' }]);
});

test('where connecting does not apply it says so quietly and does nothing', async () => {
  const chart = page(pair(), 'chart');
  expect(chart.tools.activate('connect')).toBe(false);
  expect(chart.tools.active).toBe('move');
  expect(chart.said).toEqual(['Connecting works on boards, and there is none in view.']);

  const { tools, view, saved, said, drag, fails } = page();
  tools.activate('connect');
  view.module = 'kanban';
  drag([200, 200], [600, 200]);
  expect(saved).toEqual([]);
  expect(said.at(-1)).toBe('Connecting works on boards, and this is not one.');
  view.module = 'board';
  fails('`to` of link `link-4` cannot be another link');
  drag([200, 200], [600, 200]);
  // Until the answer has come back.
  for (let turn = 0; turn < 5; turn++) await null;
  expect(said.at(-1)).toBe('`to` of link `link-4` cannot be another link');
});

test('while a link is drawn, the first thing, the one under the pointer and the way between them show', () => {
  const { tools, at } = page(), rings = [], dashes = [];
  const ctx = new Proxy({}, { get: (_, name) => ({ roundRect: (...box) => rings.push(box.slice(0, 4)), setLineDash: dash => dashes.push(dash.length) })[name] || (() => {}), set: () => true });
  tools.draw(ctx);
  tools.activate('connect');
  tools.move(at(600, 200));
  tools.draw(ctx);
  expect(rings.splice(0)).toEqual([[545, 175, 110, 50]]);
  tools.down(at(200, 200));
  tools.move(at(400, 100));
  tools.draw(ctx);
  // Over nothing: only the first thing, and a dashed way to the pointer.
  expect([rings.splice(0), dashes.splice(0).at(-1)]).toEqual([[[145, 175, 110, 50]], 2]);
  tools.move(at(560, 200));
  tools.draw(ctx);
  expect([rings.splice(0), dashes.splice(0).at(-1)]).toEqual([[[545, 175, 110, 50], [145, 175, 110, 50]], 0]);
});

test('the way out of a box towards a point leaves it at its border', () => {
  expect(edge([0, 0, 100, 40], [200, 20])).toEqual([100, 20]);
  expect(edge([0, 0, 100, 40], [50, -80])).toEqual([50, 0]);
  expect(edge([0, 0, 100, 40], [60, 20])).toEqual([60, 20]);
});
