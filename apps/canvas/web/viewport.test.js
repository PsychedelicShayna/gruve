// Run with `bun test web`.
import { expect, test } from 'bun:test';

// What the modules use of a browser.
globalThis.matchMedia = () => ({ matches: true });
globalThis.document = { documentElement: { style: { setProperty() {} }, dataset: {} } };
const { View } = await import('./painter.js');
const { Reporter, report } = await import('./viewport.js');

/** A surface 400 wide in a frame of 800 by 600 pixels, of which the conversation covers the lowest 100. */
function show(id = 's') {
  const view = new View(id);
  view.update({ nodes: [], bounds: [0, 0, 400, 250] }, 0);
  view.place([0, 0, 800, 600], 100);
  Object.assign(view.camera, { x: 200, y: 125, zoom: 2 });
  view.aim = { ...view.camera };
  return view;
}

/** A reporter whose moment of rest passes when the test says so. */
function watch() {
  const sent = [], timers = [];
  const reporter = new Reporter(message => sent.push(message) > 0, { later: run => timers.push(run) - 1, never: timer => { timers[timer] = null; } });
  return { reporter, sent, rest: () => timers.splice(0).forEach(run => run?.()) };
}

test('a report says which part of the surface is on the screen, without what the conversation covers', () => {
  expect(report(show())).toEqual({ type: 'viewport', surface: 's', frame: { x: 0, y: -25, w: 400, h: 250 }, zoom: 2, size: { w: 800, h: 500 }, fitted: false });
  // Before a view has a place there is nothing to say.
  expect(report(new View('s'))).toBe(null);
});

test('a view counts as fitted only while everything painted is in the part that is not covered', () => {
  const fit = (bounds, frame) => {
    const view = new View('s');
    view.update({ nodes: [], bounds }, 0);
    view.place(frame, 100);
    view.camera = { ...view.aim };
    return view;
  };
  const whole = fit([0, 0, 400, 250], [0, 0, 800, 600]);
  expect(report(whole).fitted).toBe(true);
  // Once the person has moved it, it no longer follows what is painted.
  whole.pan(10, 0);
  expect(report(whole).fitted).toBe(false);
  // A low frame gives the conversation less room than it covers, so the lowest things are behind it.
  const low = fit([-100, -350, 200, 700], [0, 0, 456, 200]), shows = report(low);
  expect(low.free).toBe(false);
  expect(shows.frame.y + shows.frame.h).toBeLessThan(250);
  expect(shows.fitted).toBe(false);
  // The conversation can cover more of a frame than the half the fit leaves it. Then two things far apart fit in the
  // strip above the floor, and are behind the conversation all the same.
  const strip = fit([-2075, -31, 4150, 62], [744, 400, 456, 200]);
  expect(report(strip).fitted).toBe(true);
  strip.covered = 160;
  expect(report(strip)).toMatchObject({ size: { w: 456, h: 40 }, fitted: false });
  // Covered whole, a frame still says so instead of leaving the last report standing.
  strip.covered = 222;
  expect(report(strip)).toMatchObject({ size: { w: 456, h: 1 }, fitted: false });
});

test('a scene in space says from where it is seen, unless it turns by itself', () => {
  const view = { id: 's', frame: [0, 0, 800, 600], floor: 0, free: true, camera: { target: [0, 1, 0], yaw: 0.5, pitch: 0.25, far: 4, shift: [0, 0] } };
  expect(report(view)).toEqual({ type: 'viewport', surface: 's', size: { w: 800, h: 600 }, camera: { target: [0, 1, 0], yaw: 0.5, pitch: 0.25, far: 4, moved: true } });
  // Then it says only that it is there, which takes back the camera it told before.
  expect(report({ ...view, free: false, turning: true })).toEqual({ type: 'viewport', surface: 's', size: { w: 800, h: 600 } });
  // A scene that was told to stop turning is seen from somewhere again.
  expect(report({ ...view, free: false, turning: true, space: { turn: false } }).camera.yaw).toBe(0.5);
  // So is one that a person holds where it is by zooming, which leaves it set to turn.
  expect(report({ ...view, turning: true, space: { turn: true } }).camera).toMatchObject({ yaw: 0.5, moved: true });
});

test('the camera is told when it rests, and not on its way', () => {
  const { reporter, sent, rest } = watch(), view = show();
  reporter.seen([view]);
  rest();
  expect(sent.map(s => s.frame.x)).toEqual([0]);
  // A drag draws many times, and every one of them puts the moment of rest off.
  for (let step = 0; step < 5; step++) {
    view.pan(-20, 0);
    reporter.seen([view]);
  }
  expect(sent.length).toBe(1);
  rest();
  expect(sent.map(s => s.frame.x)).toEqual([0, 50]);
  // Drawing again without moving, as for a light on a thing, tells nothing.
  reporter.seen([view]);
  rest();
  expect(sent.length).toBe(2);
});

test('every surface in view has its own report', () => {
  const { reporter, sent, rest } = watch(), [one, other] = [show('one'), show('other')];
  reporter.seen([one, other]);
  rest();
  expect(sent.map(s => s.surface)).toEqual(['one', 'other']);
  other.zoom(2, 400, 250);
  other.camera = { ...other.aim };
  reporter.seen([one, other]);
  rest();
  expect(sent.slice(2).map(s => [s.surface, s.zoom])).toEqual([['other', 4]]);
});

test('what could not be sent, or was sent to a server that is gone, is told again', () => {
  const sent = [], timers = [];
  let open = false;
  const reporter = new Reporter(message => open && sent.push(message) > 0, { later: run => timers.push(run) - 1, never() {} });
  const rest = () => timers.splice(0).forEach(run => run());
  const view = show();
  reporter.seen([view]);
  rest();
  expect(sent.length).toBe(0);
  open = true;
  reporter.seen([view]);
  rest();
  expect(sent.length).toBe(1);
  reporter.forget();
  reporter.seen([view]);
  rest();
  expect(sent.length).toBe(2);
});

test('a report that was waiting when another canvas came is not sent under its name', () => {
  const { reporter, sent, rest } = watch();
  // The camera has come to rest on the canvas that is about to be left, and its report waits for the moment of rest.
  reporter.seen([show('s')]);
  // Another canvas is opened: the page forgets what it told, before anything of the new one is drawn.
  reporter.forget();
  rest();
  expect(sent).toEqual([]);
  // What is drawn of the canvas that came is told as ever, also where its camera stands as the old one did.
  reporter.seen([show('s')]);
  rest();
  expect(sent.length).toBe(1);
});
