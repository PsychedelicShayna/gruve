// Run with `bun test web`.
import { expect, test } from 'bun:test';
import { Tools } from './tools.js';
import { moveTool } from './move-tool.js';

/** A view of 400 by 200 whose surface is the screen, with a card that can be moved and a line that cannot. */
function view() {
  const nodes = [
    { key: 'a', thing: 'a', drag: true, at: [100, 100], area: [-50, -20, 100, 40] },
    { key: 'l', thing: 'l', drag: false, at: [300, 100], area: [-20, -15, 40, 30] },
  ];
  return {
    id: 's',
    panned: [],
    hit: (x, y) => nodes.find(({ at, area: [ax, ay, w, h] }) => x >= at[0] + ax && y >= at[1] + ay && x <= at[0] + ax + w && y <= at[1] + ay + h) ?? null,
    toSurface: (x, y) => [x, y],
    pan(dx, dy) { this.panned.push([dx, dy]); },
  };
}

function page() {
  const log = [], only = view();
  const tools = new Tools({
    viewAt: (x, y) => (x >= 0 && y >= 0 && x < 400 && y < 200 ? only : undefined),
    capture: id => log.push(['capture', id]),
    release: id => log.push(['release', id]),
    settled: () => log.push(['settled']),
  });
  const at = (x, y, more) => ({ clientX: x, clientY: y, pointerId: 1, button: 0, ...more });
  return { tools, log, view: only, at };
}

/** The default tool as the page has it, writing down what it sends and points at. */
function moving() {
  const all = page();
  all.tools.register('move', moveTool({ send: message => all.log.push(['send', message]), point: ({ key }) => all.log.push(['point', key]), cursor: (name, on) => all.log.push([name, on]) }));
  return all;
}
const sent = log => log.filter(([what]) => what === 'send').map(([, message]) => message);

test('a tool is handed the view, the node, and the place on the screen and on the surface', () => {
  const { tools, view: only, at } = page(), seen = [];
  tools.register('probe', { down: point => seen.push(point) });
  tools.down(at(120, 95));
  expect(seen[0]).toMatchObject({ view: only, node: { key: 'a' }, screen: [120, 95], world: [120, 95], button: 0 });
});

test('a trembling hand is a click, and a drag begins only past the threshold', () => {
  const { tools, at } = page(), seen = [];
  tools.register('probe', { move: (_, gesture) => seen.push('move'), up: (_, { moved }) => seen.push(moved ? 'drag' : 'click') });
  tools.down(at(100, 100));
  tools.move(at(103, 102));
  tools.up(at(103, 102));
  tools.down(at(100, 100));
  tools.move(at(110, 100));
  expect(tools.dragging).toBe(true);
  tools.up(at(110, 100));
  expect(seen).toEqual(['click', 'move', 'drag']);
  expect(tools.dragging).toBe(false);
});

test('the pointer is kept for the gesture and let go after it, however it ends', () => {
  const { tools, log, at } = page();
  tools.register('probe', {});
  tools.down(at(100, 100));
  tools.up(at(100, 100));
  tools.down(at(100, 100, { pointerId: 2 }));
  tools.cancel(at(0, 0, { pointerId: 2 }));
  expect(log).toEqual([['capture', 1], ['release', 1], ['settled'], ['capture', 2], ['release', 2], ['settled']]);
});

test('a pointer that cannot be kept still gets its gesture', () => {
  const { tools, at } = page(), seen = [];
  tools.capture = () => { throw new Error('no such pointer'); };
  tools.register('probe', { down: () => seen.push('down'), up: () => seen.push('up') });
  tools.down(at(100, 100));
  tools.up(at(100, 100));
  expect(seen).toEqual(['down', 'up']);
});

test('the right button, a second pointer and a press outside of every view begin nothing', () => {
  const { tools, log, at } = page(), seen = [];
  tools.register('probe', { down: () => seen.push('down'), up: () => seen.push('up') });
  tools.down(at(100, 100, { button: 2 }));
  tools.down(at(900, 100));
  tools.down(at(100, 100));
  tools.down(at(120, 100, { pointerId: 2 }));
  tools.up(at(120, 100, { pointerId: 2 }));
  expect(seen).toEqual(['down']);
  expect(log).toEqual([['capture', 1]]);
});

test('a gesture stays with the tool and the view it began with, and a tool that is left has it cancelled', () => {
  const { tools, view: only, at } = page(), seen = [];
  const probe = name => ({ move: point => seen.push([name, 'move', point.view === only]), cancel: point => seen.push([name, 'cancel', point]), leave: () => seen.push([name, 'leave']) });
  tools.register('one', probe('one')).register('two', probe('two'));
  tools.down(at(100, 100));
  tools.move(at(900, 100));
  expect(tools.activate('two')).toBe(true);
  tools.move(at(120, 100));
  tools.up(at(120, 100));
  expect(seen).toEqual([['one', 'move', true], ['one', 'cancel', null], ['one', 'leave']]);
  expect(tools.held).toBe(null);
});

test('the first tool is the default one, which comes back when another is left or turned off', () => {
  const { tools } = page(), seen = [];
  tools.register('move', {}).register('other', { enter: () => seen.push('enter'), leave: () => seen.push('leave') }).register('shy', { enter: () => false });
  expect([tools.active, tools.special]).toEqual(['move', false]);
  expect([tools.toggle('other'), tools.active, tools.special]).toEqual([true, 'other', true]);
  expect([tools.activate('shy'), tools.activate('unknown'), tools.active]).toEqual([false, false, 'other']);
  expect([tools.toggle('other'), tools.active]).toEqual([false, 'move']);
  expect(seen).toEqual(['enter', 'leave']);
});

test('whoever shows that a tool is on hears of every change, and of nothing that changed nothing', () => {
  const { tools } = page(), seen = [];
  tools.changed = () => seen.push(tools.special);
  tools.register('move', {}).register('other', {}).register('shy', { enter: () => false });
  tools.activate('other');
  tools.activate('other');
  tools.activate('shy');
  tools.activate();
  expect(seen).toEqual([true, false]);
});

test('a right click asks whoever offers a menu, the latest first, and keeps the browser\'s own menu away only then', () => {
  const { tools, at } = page(), seen = [];
  let prevented = 0;
  const click = (x, y) => tools.context({ ...at(x, y, { button: 2 }), preventDefault: () => prevented++ });
  expect(click(100, 100)).toBe(false);
  const back = tools.menu(point => { seen.push(['first', point.node?.key]); return Boolean(point.node); });
  tools.menu(point => { seen.push(['second', point.node?.key]); return false; });
  expect([click(100, 100), click(200, 30), click(900, 30)]).toEqual([true, false, false]);
  expect(seen).toEqual([['second', 'a'], ['first', 'a'], ['second', undefined], ['first', undefined]]);
  expect(prevented).toBe(1);
  back();
  expect(click(100, 100)).toBe(false);
});

// ---------- the default tool: what the page did before there were tools ----------

test('dragging a card tells the server while it moves and where it was let go, keeping the grip', () => {
  const { tools, log, at } = moving();
  tools.down(at(90, 95));
  tools.move(at(92, 96));
  tools.move(at(130, 105));
  tools.move(at(150, 115));
  tools.up(at(160, 120));
  expect(sent(log)).toEqual([
    { type: 'move', surface: 's', id: 'a', to: [140, 110], live: true },
    { type: 'move', surface: 's', id: 'a', to: [160, 120], live: true },
    { type: 'move', surface: 's', id: 'a', to: [170, 125], live: false },
  ]);
  expect(log.some(([what]) => what === 'point')).toBe(false);
});

test('dragging the background, a line or with another button moves the view by each step', () => {
  for (const [x, more] of [[220, {}], [300, {}], [100, { button: 1 }]]) {
    const { tools, log, view: only, at } = moving();
    tools.down(at(x, 100, more));
    tools.move(at(x + 10, 100, more));
    tools.move(at(x + 14, 103, more));
    tools.up(at(x + 14, 103, more));
    expect(only.panned).toEqual([[10, 0], [4, 3]]);
    expect(sent(log)).toEqual([]);
  }
});

test('a click points at what is under it, or at nothing', () => {
  const { tools, log, at } = moving();
  for (const x of [100, 300, 220]) {
    tools.down(at(x, 100));
    tools.move(at(x + 2, 101));
    tools.up(at(x + 2, 101));
  }
  expect(log.filter(([what]) => what === 'point')).toEqual([['point', 'a'], ['point', 'l'], ['point', undefined]]);
  expect(sent(log)).toEqual([]);
});

test('a drag that the browser cuts short ends where it was, and a click that is cut short points at nothing', () => {
  const { tools, log, at } = moving();
  tools.down(at(100, 100));
  tools.move(at(140, 100));
  tools.cancel(at(150, 100));
  tools.down(at(100, 100));
  tools.cancel(at(100, 100));
  expect(sent(log).at(-1)).toEqual({ type: 'move', surface: 's', id: 'a', to: [150, 100], live: false });
  expect(log.some(([what]) => what === 'point')).toBe(false);
});

test('a drag that another tool cuts short leaves the card where it was last', () => {
  const { tools, log, at } = moving();
  tools.register('other', {});
  tools.down(at(100, 100));
  tools.move(at(140, 100));
  tools.activate('other');
  expect(sent(log).at(-1)).toEqual({ type: 'move', surface: 's', id: 'a', to: [140, 100], live: false });
});

test('the pointer shows what can be taken, and that it is held', () => {
  const { tools, log, at } = moving();
  const cursors = () => log.splice(0).filter(([what]) => what === 'grab' || what === 'grabbing');
  tools.move(at(100, 100));
  tools.move(at(300, 100));
  tools.move(at(900, 100));
  expect(cursors()).toEqual([['grab', true], ['grab', false], ['grab', false]]);
  tools.down(at(100, 100));
  tools.move(at(120, 100));
  tools.up(at(120, 100));
  expect(cursors()).toEqual([['grabbing', true], ['grabbing', false]]);
});

test('a tool may ask for another one when its gesture ends, and one that fails does not keep the pointer', () => {
  const { tools, log, at } = page(), heard = [];
  tools.register('move', {});
  tools.register('once', { up: () => tools.activate(), cancel: () => heard.push('cancel') });
  tools.register('broken', { up() { throw new Error('broken'); } });
  tools.activate('once');
  tools.down(at(100, 100));
  tools.up(at(100, 100));
  expect([tools.active, heard]).toEqual(['move', []]);
  expect(log).toEqual([['capture', 1], ['release', 1], ['settled']]);
  tools.activate('broken');
  tools.down(at(100, 100));
  expect(() => tools.up(at(100, 100))).toThrow('broken');
  tools.down(at(100, 100));
  expect(log.filter(([what]) => what === 'capture').length).toBe(3);
  // Nor does one that fails when it is left in the middle of a gesture.
  tools.register('stuck', { cancel() { throw new Error('stuck'); } });
  tools.activate('stuck');
  tools.down(at(100, 100));
  log.length = 0;
  expect(() => tools.activate()).toThrow('stuck');
  expect(log).toEqual([['release', 1], ['settled']]);
});
