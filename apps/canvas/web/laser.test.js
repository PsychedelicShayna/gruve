// Run with `bun test web`.
import { expect, test } from 'bun:test';

// What the modules use of a browser.
globalThis.matchMedia = () => ({ matches: true });
globalThis.document = { documentElement: { style: { setProperty() {} }, dataset: {} } };
const { setTheme } = await import('./palette.js');
const { View } = await import('./painter.js');
const { Tools } = await import('./tools.js');
const { Laser, glow, thin, COLOURS, BRIGHT, COOL, OUT, WAIT, MOST } = await import('./laser.js');
setTheme('dark');

/** A view of 800 by 400 that shows twice as large what lies around [100, 50] of its surface. */
function show(id = 's') {
  const view = new View(id);
  view.update({ nodes: [], bounds: [-400, -200, 800, 400] }, 0);
  view.place([0, 0, 800, 400], 0);
  Object.assign(view.camera, { x: 100, y: 50, zoom: 2 });
  return view;
}

/** A scene in space keeps the screen as it is, and knows what is under a point. */
const space = () => ({ id: 's', frame: [100, 0, 700, 400], camera: { yaw: 0 }, toSurface: (x, y) => [x, y], hit: x => ({ thing: x < 400 ? 'sun' : 'moon' }) });

/** A canvas that keeps what was drawn on it. */
function canvas() {
  const drawn = [], path = [];
  const keep = name => (...at) => path.push([name, ...at]);
  return {
    drawn,
    save() {}, restore() {}, rect() {}, clip() {},
    beginPath() { path.length = 0; },
    moveTo: keep('move'), lineTo: keep('line'), quadraticCurveTo: keep('curve'), arc: keep('arc'),
    stroke() { drawn.push({ style: this.strokeStyle, width: this.lineWidth, path: [...path] }); },
  };
}

function page(view = show()) {
  const sent = [], said = [], waits = [];
  const tools = new Tools({ viewAt: () => view });
  tools.register('move', {});
  const state = { clock: 1000, still: false, online: true };
  const laser = new Laser().start({
    tools,
    send: message => { if (state.online) sent.push(message); return state.online; },
    say: text => said.push(text),
    view: id => (id === view.id ? view : null),
    now: () => state.clock,
    still: () => state.still,
    later: (run, after) => waits.push(after),
  });
  const at = (x, y) => ({ clientX: x, clientY: y, pointerId: 1, button: 0 });
  const drag = (from, ...to) => {
    tools.down(at(...from));
    for (const step of to) tools.move(at(...step));
    tools.up(at(...to.at(-1)));
  };
  const click = (x, y) => { tools.down(at(x, y)); tools.up(at(x, y)); };
  /** The server tells every page of a stroke it was sent. */
  const echo = (message = sent.at(-1), more = {}) => laser.hear({ stroke: message, reads: 'Green: around #1', bounds: [0, 0, 40, 20], closed: true, ...more });
  return { tools, laser, sent, said, waits, state, drag, click, echo, view };
}

test('a drag is sent once, when it ends, in surface units and with the zoom it was drawn at', () => {
  const { laser, sent, drag, tools } = page();
  laser.turn(true);
  expect(tools.active).toBe('laser');
  drag([400, 200], [420, 200], [440, 220], [400, 240]);
  expect(sent).toHaveLength(1);
  const [{ id, ...stroke }] = sent;
  expect(id).toMatch(/^[a-z0-9]+$/);
  // The middle of the frame shows [100, 50], and a pixel is half a unit.
  expect(stroke).toEqual({ type: 'laser', surface: 's', color: 'leaf', zoom: 2, points: [[100, 50], [110, 50], [120, 60], [100, 70]] });
});

test('a long stroke is thinned out and keeps both of its ends', () => {
  const { laser, sent, drag } = page();
  laser.turn(true);
  drag([10, 10], ...Array.from({ length: 300 }, (_, i) => [13 + i * 2.5, 10 + (i % 7)]));
  expect(sent[0].points).toHaveLength(MOST);
  expect(sent[0].points[0]).toEqual([-95, -45]);
  expect(sent[0].points.at(-1)[0]).toBeCloseTo((13 + 299 * 2.5 - 400) / 2 + 100, 0);
  expect(thin([1, 2, 3], 2)).toEqual([1, 3]);
});

test('a click is a point, and a trembling hand makes no line of it', () => {
  const { laser, sent, tools, click } = page();
  laser.turn(true);
  click(400, 200);
  tools.down({ clientX: 500, clientY: 200, pointerId: 1, button: 0 });
  tools.move({ clientX: 503, clientY: 202, pointerId: 1, button: 0 });
  tools.up({ clientX: 503, clientY: 202, pointerId: 1, button: 0 });
  expect(sent.map(stroke => stroke.points)).toEqual([[[100, 50]], [[150, 50]]]);
});

test('every drag has another colour, and none that still waits is given twice', () => {
  const { laser, sent, drag, echo } = page();
  laser.turn(true);
  for (let i = 0; i < 7; i++) drag([100, 100], [200, 100 + i]);
  // After six the first colour comes again, as the server lets the older stroke of that colour go.
  expect(sent.map(stroke => stroke.color)).toEqual([...COLOURS, COLOURS[0]]);
  // The assistant has heard of all but the pink one: pink is left out the next time round.
  laser.hear({ gone: sent.filter(stroke => stroke.color !== 'rose').map(stroke => stroke.id) });
  drag([100, 100], [200, 100]);
  drag([100, 100], [200, 110]);
  expect(sent.slice(-2).map(stroke => stroke.color)).toEqual(['amber', 'sky']);
  expect(echo).toBeDefined();
});

test('a stroke is bright, cools down to an ember and goes out when the assistant has heard of it', () => {
  const stroke = { born: 0, gone: null };
  expect(glow(stroke, 0)).toEqual({ width: 4, alpha: 1, halo: 0.22 });
  expect(glow(stroke, BRIGHT - 1)).toEqual({ width: 4, alpha: 1, halo: 0.22 });
  const cooling = glow(stroke, BRIGHT + COOL / 2);
  expect(cooling.width).toBe(3);
  expect(cooling.alpha).toBeCloseTo(0.75);
  expect(glow(stroke, BRIGHT + COOL)).toEqual({ width: 2, alpha: 0.5, halo: 0 });
  expect(glow(stroke, WAIT - 1)).toEqual({ width: 2, alpha: 0.5, halo: 0 });
  // A minute after the last stroke nobody is told of it any more.
  expect(glow(stroke, WAIT + OUT / 2).alpha).toBeCloseTo(0.25);
  expect(glow(stroke, WAIT + OUT)).toBeNull();
  // A newer stroke keeps it: they are one drawing.
  expect(glow(stroke, WAIT + OUT, 30000)).toEqual({ width: 2, alpha: 0.5, halo: 0 });
  // Told while it was still bright.
  expect(glow({ born: 0, gone: 1000 }, 1000 + OUT / 2).alpha).toBeCloseTo(0.5);
  expect(glow({ born: 0, gone: 1000 }, 1000 + OUT)).toBeNull();
  // Without motion there are only the three steps.
  expect(glow(stroke, BRIGHT + COOL / 4, 0, true)).toEqual({ width: 4, alpha: 1, halo: 0.22 });
  expect(glow(stroke, BRIGHT + COOL * 0.75, 0, true)).toEqual({ width: 2, alpha: 0.5, halo: 0 });
  expect(glow({ born: 0, gone: 1000 }, 1001, 0, true)).toBeNull();
});

test('strokes are painted where they were drawn, also after the camera moved', () => {
  const { laser, drag, click, state, view, waits } = page(), ctx = canvas();
  laser.turn(true);
  drag([400, 200], [440, 200], [440, 240]);
  click(100, 100);
  expect(laser.draw(ctx, state.clock)).toBe(false);
  // A halo and a core for each, in its own colour: a line and a ring.
  expect(ctx.drawn.map(({ width }) => width)).toEqual([12, 4, 12, 4]);
  expect(ctx.drawn[1].style).toBe('rgba(147,217,137,1)');
  expect(ctx.drawn[1].path[0]).toEqual(['move', 400, 200]);
  expect(ctx.drawn[3].style).toBe('rgba(255,130,150,1)');
  expect(ctx.drawn[3].path).toEqual([['arc', 100, 100, 10, 0, 2 * Math.PI]]);
  // Nothing changes until it cools, so the picture rests until then.
  expect(waits.at(-1)).toBe(BRIGHT + 20);
  // The camera moves: the stroke stays on what it was drawn on.
  view.camera.x += 50;
  ctx.drawn.length = 0;
  laser.draw(ctx, state.clock);
  expect(ctx.drawn[1].path[0]).toEqual(['move', 300, 200]);
  // While it cools the picture keeps moving, and the ember has no halo.
  expect(laser.draw(ctx, state.clock + BRIGHT + 100)).toBe(true);
  ctx.drawn.length = 0;
  expect(laser.draw(ctx, state.clock + BRIGHT + COOL)).toBe(false);
  expect(ctx.drawn.map(({ width }) => width)).toEqual([2, 2]);
  expect(ctx.drawn[0].style).toBe('rgba(147,217,137,0.5)');
});

test('what the server tells: how a stroke was read, the strokes of other windows, and when they are over', () => {
  const { laser, sent, said, drag, echo, state } = page(), ctx = canvas();
  laser.turn(true);
  drag([400, 200], [440, 200], [440, 240], [405, 235]);
  echo();
  // The window that drew it shows how it was read, and anyone can ask for its outline.
  expect(said.at(-1)).toBe('Green: around #1');
  expect(laser.last()).toEqual({ surface: 's', bounds: { x: 0, y: 0, w: 40, h: 20 }, closed: true, color: 'leaf', id: sent[0].id });
  // Another window drew one: it shows here, too, and takes its colour.
  laser.hear({ stroke: { id: 'other', surface: 's', color: 'rose', zoom: 1, points: [[0, 0], [50, 50]] }, reads: 'Pink: through empty space', bounds: [0, 0, 50, 50], closed: false });
  expect(said.at(-1)).toBe('Green: around #1');
  expect(laser.last().id).toBe('other');
  laser.draw(ctx, state.clock);
  expect(ctx.drawn).toHaveLength(4);
  drag([100, 100], [200, 100]);
  expect(sent.at(-1).color).toBe('amber');
  // The assistant heard of the first two. They go out, and the outline stays for whoever cuts along it.
  laser.hear({ gone: [sent[0].id, 'other'], wiped: false });
  expect(laser.draw(ctx, state.clock + 10)).toBe(true);
  ctx.drawn.length = 0;
  laser.draw(ctx, state.clock + OUT);
  expect(ctx.drawn).toHaveLength(2);
  expect(laser.last().id).toBe('other');
  // Its words were stopped before it answered: the strokes wait again, as embers.
  echo(sent[0], { again: true });
  laser.hear({ stroke: { id: 'other', surface: 's', color: 'rose', zoom: 1, points: [[0, 0], [50, 50]] }, again: true, bounds: [0, 0, 50, 50] });
  ctx.drawn.length = 0;
  laser.draw(ctx, state.clock + OUT);
  expect(ctx.drawn.map(({ width }) => width)).toEqual([12, 4, 2, 2]);
  expect(said).toHaveLength(2);
});

test('Escape and a word take back what waits, and nothing more', () => {
  const { laser, sent, drag, state } = page(), ctx = canvas();
  expect(laser.wipe()).toBe(false);
  expect(sent).toEqual([]);
  laser.turn(true);
  drag([400, 200], [440, 200]);
  laser.hear({ stroke: sent[0], reads: 'Green: through empty space', bounds: [100, 50, 20, 0], closed: false });
  expect(laser.wipe()).toBe(true);
  expect(sent.at(-1)).toEqual({ type: 'laser', wipe: true });
  laser.hear({ gone: [sent[0].id], wiped: true });
  expect(laser.last()).toBeNull();
  laser.draw(ctx, state.clock + OUT);
  expect(ctx.drawn).toEqual([]);
  // Nothing is left, so Escape is free for something else. The word is carried out by the server itself.
  expect(laser.wipe()).toBe(false);
  expect(sent).toHaveLength(2);
});

test('dictated words are held from the press to the release, and the stroke ends where it was released', () => {
  const { laser, sent, tools } = page();
  const held = [];
  laser.hold = on => held.push([on, sent.length]);
  laser.turn(true);
  const at = (x, y) => ({ clientX: x, clientY: y, pointerId: 1, button: 0 });
  tools.down(at(400, 200));
  tools.move(at(440, 200));
  expect(held).toEqual([[true, 0]]);
  // A quick hand: no move was seen between there and the release. The words are let go after the stroke was sent.
  tools.up(at(520, 200));
  expect(held).toEqual([[true, 0], [false, 1]]);
  expect(sent[0].points).toHaveLength(3);
  expect(sent[0].points[2][0] - sent[0].points[1][0]).toBeCloseTo(2 * (sent[0].points[1][0] - sent[0].points[0][0]));
  // A stroke that is cut short lets them go as well.
  tools.down(at(400, 200));
  tools.cancel(at(400, 200));
  expect(held.slice(2)).toEqual([[true, 1], [false, 1]]);
});

test('a drag that was only seen at its press and its release is a line', () => {
  const { sent, tools, laser } = page();
  laser.turn(true);
  const at = (x, y) => ({ clientX: x, clientY: y, pointerId: 1, button: 0 });
  tools.down(at(400, 200));
  tools.up(at(500, 200));
  expect(sent[0].points).toEqual([[100, 50], [150, 50]]);
  // A hand that only trembles still makes a point.
  tools.down(at(400, 200));
  tools.up(at(403, 200));
  expect(sent[1].points).toEqual([[100, 50]]);
});

test('a stroke the server refused goes out, and with reduced motion it cools in one step', () => {
  const { laser, sent, drag, state, waits } = page(), ctx = canvas();
  laser.turn(true);
  drag([400, 200], [440, 200]);
  state.still = true;
  laser.draw(ctx, state.clock + BRIGHT + 20);
  expect(waits.at(-1)).toBeLessThan(COOL);
  laser.hear({ gone: [sent[0].id], wiped: false });
  ctx.drawn.length = 0;
  laser.draw(ctx, state.clock + 1);
  expect(ctx.drawn).toEqual([]);
});

test('a stroke that cannot be sent does not pretend to wait', () => {
  const { laser, drag, state } = page(), ctx = canvas();
  state.online = false;
  laser.turn(true);
  drag([400, 200], [440, 200]);
  laser.draw(ctx, state.clock);
  expect(ctx.drawn).toHaveLength(2);
  ctx.drawn.length = 0;
  laser.draw(ctx, state.clock + BRIGHT + OUT);
  expect(ctx.drawn).toEqual([]);
});

test('over a scene in space the stroke says what it met, and stays where it was drawn on the screen', () => {
  const { laser, sent, drag, state } = page(space()), ctx = canvas();
  laser.turn(true);
  drag([200, 100], [300, 100], [500, 120], [600, 100]);
  expect(sent[0]).toMatchObject({ surface: 's', color: 'leaf', over: ['sun', 'moon'], points: [[100, 100], [200, 100], [400, 120], [500, 100]] });
  expect(sent[0].zoom).toBeUndefined();
  laser.draw(ctx, state.clock);
  expect(ctx.drawn[1].path[0]).toEqual(['move', 200, 100]);
  // Another window sees the scene from elsewhere, so it shows nothing of that stroke.
  const other = page(space());
  other.laser.hear({ stroke: sent[0], reads: 'Green: over #1 and #2', bounds: null, closed: false });
  other.laser.draw(ctx, state.clock);
  expect(ctx.drawn).toHaveLength(2);
  expect(other.laser.last()).toBeNull();
});

test('a key, a word and a button turn it on, and it is left as easily', () => {
  const { laser, tools, said } = page();
  const key = (code, more = {}) => ({ code, altKey: true, repeat: false, preventDefault() {}, ...more });
  expect(laser.key(key('KeyP'))).toBe(true);
  expect([laser.on, tools.special, said.at(-1)]).toEqual([true, true, 'Laser pointer. Esc leaves.']);
  // Holding the key down does not flicker, and other keys are not its business.
  expect(laser.key(key('KeyP', { repeat: true }))).toBe(false);
  expect(laser.key(key('KeyL'))).toBe(false);
  expect(laser.key(key('KeyP', { altKey: false }))).toBe(false);
  expect(laser.on).toBe(true);
  laser.key(key('KeyP'));
  expect(laser.on).toBe(false);
  // By voice "laser" turns it on, however often it is said, and "laser off" turns it off.
  expect([laser.turn(true), laser.turn(true), laser.turn(false), laser.turn(false)]).toEqual([true, true, false, false]);
  // Turning it off leaves another tool alone.
  tools.register('connect', {});
  tools.activate('connect');
  laser.turn(false);
  expect(tools.active).toBe('connect');
  const { id, label, glyph, run, state } = laser.button;
  expect([id, label, glyph.startsWith('<path'), state().on]).toEqual(['laser', 'Laser pointer', true, false]);
  run();
  expect(state()).toEqual({ on: true, label: 'Put the laser pointer away' });
  // A stroke that is cut short by leaving is not sent.
  tools.down({ clientX: 10, clientY: 10, pointerId: 1, button: 0 });
  tools.move({ clientX: 100, clientY: 10, pointerId: 1, button: 0 });
  tools.activate();
  expect(laser.held).toBeNull();
});
