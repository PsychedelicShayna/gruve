// Run with `bun test web`.
import { expect, test } from 'bun:test';
import { Tools } from './tools.js';
import { moveTool } from './move-tool.js';
import { LEAST, REACH, grip, handleTool } from './handle-tool.js';

/**
 * A view of 800 by 400 whose surface is the screen: two cards and a box that can be dragged, a group that cannot, and a
 * slice that is a part of a thing. The server said that the group moves and the box has a size.
 */
function view() {
  const nodes = [
    { key: 'g', thing: 'g', drag: false, at: [200, 100], area: [-180, -80, 360, 160] },
    { key: 'a', thing: 'a', drag: true, at: [100, 100], area: [-50, -20, 100, 40] },
    { key: 'b', thing: 'b', drag: true, at: [300, 100], area: [-50, -20, 100, 40] },
    { key: 'box', thing: 'box', drag: true, at: [600, 200], area: [-60, -40, 120, 80] },
    { key: 's/Rent', thing: 's', part: 'Rent', drag: false, at: [600, 350], area: [-20, -20, 40, 40] },
  ];
  const inside = ({ at, area: [ax, ay, w, h] }, x, y) => x >= at[0] + ax && y >= at[1] + ay && x <= at[0] + ax + w && y <= at[1] + ay + h;
  return {
    id: 's',
    frame: [0, 0, 800, 400],
    camera: { x: 400, y: 200, zoom: 1 },
    actors: new Map(nodes.map(node => [node.key, { node }])),
    pointed: new Set(),
    handles: { g: 'move', box: 'size' },
    panned: [],
    // The topmost is the last that was painted.
    hit: (x, y) => nodes.findLast(node => inside(node, x, y)) ?? null,
    toSurface: (x, y) => [x, y],
    pan(dx, dy) { this.panned.push([dx, dy]); },
  };
}

/** The page's default tool with the handles on it, writing down what it sends and what a click points at. */
function page(...pointed) {
  const only = view(), sent = [], clicks = [], cursors = new Set();
  pointed.forEach(key => only.pointed.add(key));
  const tools = new Tools({ viewAt: () => only });
  const base = moveTool({ send: message => sent.push(message), point: ({ key }) => clicks.push(key ?? null) });
  tools.register('move', handleTool(base, { send: message => sent.push(message), views: () => [only], cursor: (name, on) => (on ? cursors.add(name) : cursors.delete(name)) }));
  const at = (x, y, more) => ({ clientX: x, clientY: y, pointerId: 1, button: 0, ...more });
  const drag = (from, ...to) => {
    tools.down(at(...from));
    to.forEach(step => tools.move(at(...step)));
    tools.up(at(...to.at(-1)));
  };
  return { tools, view: only, sent, clicks, cursors, at, drag };
}

test('a thing that is not pointed at is dragged as before, and so is the view', () => {
  const { drag, sent, view: only } = page();
  drag([100, 100], [150, 120]);
  expect(sent).toEqual([{ type: 'move', surface: 's', id: 'a', to: [150, 120], live: true }, { type: 'move', surface: 's', id: 'a', to: [150, 120], live: false }]);
  // A group that is not pointed at is ground: the drag moves the view.
  sent.length = 0;
  drag([200, 40], [230, 40]);
  expect(sent).toEqual([]);
  expect(only.panned).toEqual([[30, 0]]);
});

test('one thing that is pointed at alone is still dragged by the default tool', () => {
  const { drag, sent } = page('a');
  drag([100, 100], [150, 120]);
  expect(sent.every(message => !('with' in message))).toBe(true);
  expect(sent.at(-1)).toEqual({ type: 'move', surface: 's', id: 'a', to: [150, 120], live: false });
});

test('dragging one of several things that are pointed at takes the others along', () => {
  const { drag, sent, view: only } = page('a', 'b', 's/Rent');
  drag([110, 105], [160, 105], [210, 125]);
  expect(sent).toEqual([
    { type: 'move', surface: 's', id: 'a', to: [150, 100], live: true, with: ['b'] },
    { type: 'move', surface: 's', id: 'a', to: [200, 120], live: true, with: ['b'] },
    { type: 'move', surface: 's', id: 'a', to: [200, 120], live: false, with: ['b'] },
  ]);
  expect(only.panned).toEqual([]);
});

test('a group that is pointed at moves, and takes what else is pointed at', () => {
  const { drag, sent } = page('g');
  drag([200, 40], [260, 70]);
  expect(sent.at(-1)).toEqual({ type: 'move', surface: 's', id: 'g', to: [260, 130], live: false, with: [] });
  const more = page('g', 'box');
  more.drag([200, 40], [260, 70]);
  expect(more.sent.at(-1).with).toEqual(['box']);
});

test('a drag that begins on something that is not pointed at leaves what is pointed at alone', () => {
  const { drag, sent } = page('a', 'b');
  drag([600, 200], [650, 200]);
  expect(sent.at(-1)).toEqual({ type: 'move', surface: 's', id: 'box', to: [650, 200], live: false });
});

test('a click on one of several pointed things still takes the pointing back', () => {
  const { tools, at, sent, clicks } = page('a', 'b');
  tools.down(at(100, 100));
  tools.move(at(102, 101));
  tools.up(at(102, 101));
  expect(sent).toEqual([]);
  expect(clicks).toEqual(['a']);
});

test('only one pointed thing with a size has a grip, at the corner of its ring', () => {
  expect(grip(page().view)).toBe(null);
  expect(grip(page('a').view)).toBe(null);
  expect(grip(page('box', 'a').view)).toBe(null);
  const found = grip(page('box').view);
  expect(found.node.key).toBe('box');
  expect(found.at).toEqual([667, 247]);
  // It follows the camera.
  const { view: far } = page('box');
  far.camera = { x: 600, y: 200, zoom: 2 };
  expect(grip(far).at).toEqual([400 + 120 + 7, 200 + 80 + 7]);
});

test('a press near the grip resizes about the middle, and the corner follows the pointer', () => {
  const { drag, sent, clicks, view: only } = page('box');
  // Twenty pixels off the grip is near enough. The corner of the box is at 660, 240.
  drag([667 + 14, 247 + 14], [721, 281], [741, 301]);
  expect(sent).toEqual([
    { type: 'size', surface: 's', id: 'box', size: [200, 120], live: true },
    { type: 'size', surface: 's', id: 'box', size: [240, 160], live: true },
    { type: 'size', surface: 's', id: 'box', size: [240, 160], live: false },
  ]);
  expect(only.panned).toEqual([]);
  expect(clicks).toEqual([]);
});

test('a picture has its grip on the corner of the picture, and the title under it does not count into its size', () => {
  const { drag, sent, view: only } = page();
  // A picture of 120 by 80 with a title of 30 under it: the whole is 110 high, and the picture is its upper part.
  const photo = { key: 'photo', thing: 'photo', drag: true, at: [300, 300], area: [-60, -55, 120, 110], shapes: [{ shape: 'image', asset: 'h', rect: [-60, -55, 120, 80] }, { shape: 'text', at: [0, 33], lines: ['Route'] }] };
  only.actors.set('photo', { node: photo });
  only.handles.photo = 'size';
  only.pointed.add('photo');
  // The corner of the picture is at 360, 325, above the title, and not at the corner of the whole at 360, 355.
  expect(grip(only).at).toEqual([367, 332]);
  // The middle of the picture is at 300, 285. Twenty further out on each side is forty more of each.
  drag([367, 332], [387, 352]);
  expect(sent.at(-1)).toEqual({ type: 'size', surface: 's', id: 'photo', size: [160, 120], live: false });
});

test('a thing never gets too small to take hold of, and a click on the grip changes nothing', () => {
  const { drag, tools, at, sent, clicks, view: only } = page('box');
  drag([667, 247], [500, 100]);
  expect(sent.at(-1)).toEqual({ type: 'size', surface: 's', id: 'box', size: [214, 214], live: false });
  sent.length = 0;
  drag([667, 247], [607, 207]);
  expect(sent.at(-1).size).toEqual([LEAST, LEAST]);
  sent.length = 0;
  tools.down(at(667, 247));
  tools.up(at(667, 247));
  expect(sent).toEqual([]);
  expect(clicks).toEqual([]);
  expect([...only.pointed]).toEqual(['box']);
});

test('beyond its reach the grip is not there, and a drag is what it was', () => {
  const { drag, sent, view: only } = page('box');
  drag([667 + REACH, 247 + REACH], [750, 300]);
  expect(sent).toEqual([]);
  expect(only.panned.length).toBe(1);
});

test('a resize that the browser cuts short ends where the pointer was', () => {
  const { tools, at, sent } = page('box');
  tools.down(at(667, 247));
  tools.move(at(707, 267));
  tools.cancel(at(717, 277));
  expect(sent.at(-1)).toEqual({ type: 'size', surface: 's', id: 'box', size: [220, 140], live: false });
  // Another tool taking over has no point to give: it stays as it was last.
  tools.register('other', {});
  tools.down(at(667, 247));
  tools.move(at(707, 267));
  tools.activate('other');
  expect(sent.at(-1)).toEqual({ type: 'size', surface: 's', id: 'box', size: [200, 120], live: false });
});

test('the pointer shows what a drag would take', () => {
  const { tools, at, cursors } = page('box', 'g');
  tools.move(at(200, 40));
  expect([...cursors]).toEqual(['grab']);
  const one = page('box');
  one.tools.move(one.at(670, 250));
  expect([...one.cursors]).toEqual(['size']);
  one.tools.move(one.at(200, 40));
  expect([...one.cursors]).toEqual([]);
});

test('on the thing itself only the dot takes the grip, so a small thing can still be clicked and moved', () => {
  const one = page('box');
  // 17 px from the grip, but on the box: its body.
  one.drag([655, 235], [675, 235]);
  expect(one.sent.at(-1)).toEqual({ type: 'move', surface: 's', id: 'box', to: [620, 200], live: false });
  one.sent.length = 0;
  one.tools.down(one.at(655, 235));
  one.tools.up(one.at(655, 235));
  expect([one.sent, one.clicks]).toEqual([[], ['box']]);
  // Beside the box the reach is as generous as before, and on the dot the grip wins also over the box.
  one.drag([667 + REACH - 2, 247], [667 + REACH + 18, 247]);
  expect(one.sent.at(-1).type).toBe('size');
  one.drag([660, 240], [680, 240]);
  expect(one.sent.at(-1).type).toBe('size');
});

test('a neighbour within reach of the grip is still clicked and moved, not the grip', () => {
  const one = page('box');
  // A card whose corner is 19 px from the grip of the box, which is at 667, 247.
  const near = { key: 'n', thing: 'n', drag: true, at: [700, 262], area: [-20, -10, 40, 20] };
  one.view.actors.set('n', { node: near });
  const hit = one.view.hit;
  one.view.hit = (x, y) => (x >= 680 && x <= 720 && y >= 252 && y <= 272 ? near : hit(x, y));
  one.tools.down(one.at(684, 256));
  one.tools.up(one.at(684, 256));
  expect([one.sent, one.clicks]).toEqual([[], ['n']]);
  one.drag([684, 256], [704, 256]);
  expect(one.sent.at(-1)).toEqual({ type: 'move', surface: 's', id: 'n', to: [720, 262], live: false });
  // On the dot itself the grip still wins, and so it does on the ground at the same distance.
  one.view.hit = () => near;
  one.drag([670, 250], [690, 250]);
  expect(one.sent.at(-1).type).toBe('size');
  one.view.hit = () => null;
  one.drag([684, 256], [704, 256]);
  expect(one.sent.at(-1).type).toBe('size');
});

test('a side that is thinner than the least stays as thin while the other is pulled', () => {
  const one = page('box');
  one.view.actors.get('box').node.area = [-60, -5, 120, 10];
  one.drag([670, 212], [710, 212]);
  expect(one.sent.at(-1)).toEqual({ type: 'size', surface: 's', id: 'box', size: [200, 10], live: false });
  one.drag([670, 212], [710, 300]);
  expect(one.sent.at(-1).size).toEqual([200, 186]);
});
