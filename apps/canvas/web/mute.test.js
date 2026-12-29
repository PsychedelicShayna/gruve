// The mute button, with a browser that only remembers.
import { beforeEach, expect, test } from 'bun:test';

const stored = new Map();
const storage = { getItem: key => stored.get(key) ?? null, setItem: (key, value) => stored.set(key, value), removeItem: key => stored.delete(key) };
globalThis.localStorage ??= storage;
globalThis.document ??= {};

const { mute } = await import('./mute.js');
const { voice } = await import('./voice.js');
const { live } = await import('./live.js');
const { controls } = await import('./controls.js');

beforeEach(() => {
  // The other tests in this process have their own browser. Nothing here starts the button, so their dock stays theirs.
  globalThis.localStorage = storage;
  stored.clear();
  mute.restore();
});

test('muting silences the reading voice and the live voice, and nothing else', () => {
  const [off, state] = [voice.off, live.state];
  expect([mute.on, voice.muted, live.muted, mute.state().on]).toEqual([false, false, false, false]);
  mute.toggle();
  expect([mute.on, voice.muted, live.muted]).toEqual([true, true, true]);
  expect(mute.state()).toMatchObject({ on: true, label: 'Unmute the voice' });
  // Reading aloud is still switched on, and no conversation was ended or begun.
  expect([voice.off, live.state]).toEqual([off, state]);
  mute.toggle();
  expect([mute.on, voice.muted, live.muted]).toEqual([false, false, false]);
  expect(mute.state()).toMatchObject({ on: false, label: 'Mute the voice' });
});

test('what was chosen is still so after the page is loaded again', () => {
  mute.set(true);
  expect(stored.get('mute')).toBe('on');
  // A new page knows nothing but what the browser kept.
  [mute.on, voice.muted] = [false, false];
  live.mute(false);
  mute.restore();
  expect([mute.on, voice.muted, live.muted]).toEqual([true, true, true]);
  mute.set(false);
  mute.restore();
  expect([mute.on, voice.muted, live.muted]).toEqual([false, false, false]);
});

test('the button is only there where something can speak', () => {
  const there = live.there;
  live.there = false;
  expect(mute.state().hidden).toBe(!voice.there);
  live.there = true;
  expect(mute.state().hidden).toBe(false);
  live.there = there;
});

test('the button joins the dock when the page starts it, and with what the browser remembers', () => {
  // The dock of this process belongs to other tests, so this one only notes what would join it.
  const [action, changed, joined] = [controls.action, voice.changed, []];
  controls.action = spec => { joined.push(spec); return { refresh() {} }; };
  stored.set('mute', 'on');
  mute.start();
  [controls.action, voice.changed] = [action, changed];
  expect(joined.map(({ id, order }) => [id, order])).toEqual([['mute', 200]]);
  expect([mute.on, voice.muted, live.muted, joined[0].state().on]).toEqual([true, true, true, true]);
  joined[0].run();
  expect([mute.on, stored.get('mute')]).toEqual([false, 'off']);
});
