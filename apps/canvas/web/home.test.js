// Run with `bun test web`.
import { expect, test } from 'bun:test';

// What the modules use of a browser.
globalThis.matchMedia = () => ({ matches: true });
globalThis.document = { documentElement: { style: { setProperty() {} }, dataset: {} } };
const { chosen, hint, home, line, pressed, spoken, when } = await import('./home.js');
const { framing } = await import('./preview.js');

const at = (...date) => new Date(...date).getTime();
const canvases = [{ id: 'a', n: 1 }, { id: 'b', n: 2 }, { id: 'broken', problem: 'damaged' }];

test('the line under a title says when it changed and what it holds', () => {
  const now = at(2026, 4, 20, 16, 0);
  expect(line({ changed: at(2026, 4, 20, 14, 5), kinds: ['board', 'chart'] }, false, now)).toBe('today 14:05 · board, chart');
  expect(line({ changed: at(2026, 4, 19, 23, 59), kinds: ['board'] }, true, now)).toBe('yesterday 23:59 · board · open now');
  expect(line({ changed: at(2026, 4, 20, 9, 0), kinds: [] }, false, now)).toBe('today 09:00 · empty');
  expect(line({ changed: 0, problem: 'damaged' }, false, now)).toBe('cannot be opened');
});

test('an older day is a date, with its year when that is another one', () => {
  const now = at(2026, 4, 20, 0, 10);
  expect(when(at(2026, 4, 19, 23, 50), now)).toBe('yesterday 23:50');
  expect(when(at(2026, 2, 3, 12, 0), now)).toBe('3 Mar');
  expect(when(at(2025, 11, 31, 12, 0), now)).toBe('31 Dec 2025');
});

test('a digit opens the canvas with that number only while nothing is typed', () => {
  const state = { on: true, typed: '', canvases };
  expect(pressed({ key: '2' }, state)).toEqual({ open: 'b' });
  // In the middle of a sentence it is a word.
  expect(pressed({ key: '2' }, { ...state, typed: 'add ' })).toBeUndefined();
  expect(pressed({ key: '2' }, { ...state, on: false })).toBeUndefined();
  expect(pressed({ key: '2', ctrlKey: true }, state)).toBeUndefined();
  // A number that nothing has opens nothing, and is not typed into the words either.
  expect(pressed({ key: '3' }, state)).toBe('nothing');
  expect(pressed({ key: '0' }, state)).toBeUndefined();
  // Only from the empty words: not from another field, not while a word is being composed, not under a question.
  expect(pressed({ key: '2' }, { ...state, focused: false })).toBeUndefined();
  expect(pressed({ key: '2', isComposing: true }, state)).toBeUndefined();
  expect(pressed({ key: '2' }, { ...state, above: true })).toBeUndefined();
  expect(pressed({ key: 'Escape' }, { ...state, above: true })).toBeUndefined();
});

test('a number alone is said to Home, and everything else to the assistant', () => {
  expect(spoken('Open three.')).toBe(3);
  expect(spoken('open 12, please')).toBe(12);
  for (const text of ['open three more cards', 'three', 'open', 'open 0', 'open 100', 'open canvas three', '3 cards']) expect(spoken(text)).toBeUndefined();
});

test('undo does not reach the canvas behind Home', () => {
  const state = { on: true, typed: '', canvases };
  expect(pressed({ key: 'z', ctrlKey: true }, state)).toBe('nothing');
  expect(pressed({ key: 'Z', ctrlKey: true, shiftKey: true }, state)).toBe('nothing');
  // In the words it undoes what was typed.
  expect(pressed({ key: 'z', ctrlKey: true }, { ...state, typed: 'add' })).toBeUndefined();
  expect(pressed({ key: 'z', ctrlKey: true }, { ...state, on: false })).toBeUndefined();
});

test('the Home key shows it, and Escape and Tab stay with it while it is there', () => {
  const off = { on: false, typed: '', canvases };
  expect(pressed({ key: 'Home' }, off)).toBe('show');
  expect(pressed({ key: 'Home', ctrlKey: true }, off)).toBe('show');
  // In words the key moves the caret and selects, with Ctrl too.
  expect(pressed({ key: 'Home' }, { ...off, typed: 'add a card' })).toBeUndefined();
  expect(pressed({ key: 'Home', ctrlKey: true }, { ...off, typed: 'add a card' })).toBeUndefined();
  expect(pressed({ key: 'Home', ctrlKey: true, shiftKey: true }, off)).toBeUndefined();
  expect(pressed({ key: 'Home' }, { ...off, focused: false })).toBeUndefined();
  expect(pressed({ key: 'Escape' }, off)).toBeUndefined();
  expect(pressed({ key: 'Tab' }, off)).toBeUndefined();
  const on = { ...off, on: true };
  expect(pressed({ key: 'Escape' }, on)).toBe('hide');
  expect(pressed({ key: 'Tab' }, on)).toBe('nothing');
});

test('the example to say names a number that is there', () => {
  expect(hint(canvases, true)).toBe('Say “open two” or “new canvas”');
  expect(hint([canvases[0]], true)).toBe('Say “open one” or “new canvas”');
  expect(hint(canvases, false)).toBe('Say “open two”');
  expect(hint([], false)).toBe('');
});

test('a small picture holds all of a scene, in the middle', () => {
  expect(framing([0, 0, 600, 100], 320, 200)).toEqual({ x: 300, y: 50, zoom: 292 / 600 });
  expect(framing([-50, -400, 100, 800], 320, 200)).toEqual({ x: 0, y: 0, zoom: 172 / 800 });
  // A single small thing is not blown up to fill it.
  expect(framing([0, 0, 10, 10], 320, 200).zoom).toBe(1.3);
});

test('Home goes away when another canvas is opened, or the open one is gone on with while Home came by itself', () => {
  const page = { doc: 'main', rev: 4, on: true, unasked: true };
  expect(chosen({ doc: 'other', rev: 5 }, page)).toBe(true);
  expect(chosen({ doc: 'main', rev: 5 }, page)).toBe(true);
  // The same picture again, as after a connection came back, is no change.
  expect(chosen({ doc: 'main', rev: 4 }, page)).toBe(false);
  // A person who asked for Home keeps it while the assistant paints behind it.
  expect(chosen({ doc: 'main', rev: 5 }, { ...page, unasked: false })).toBe(false);
  expect(chosen({ doc: 'other', rev: 5 }, { ...page, unasked: false })).toBe(true);
  // The first picture a page gets chooses nothing.
  expect(chosen({ doc: 'main', rev: 1 }, { on: true, unasked: true })).toBe(false);
});

test('a list that arrives after Home was closed or another canvas came does not bring it back', async () => {
  const element = () => ({ dataset: {}, classList: { add() {}, remove() {}, toggle() {} }, append() {}, before() {}, setAttribute() {}, removeAttribute() {}, addEventListener() {}, replaceChildren() {} });
  Object.assign(document, { createElement: element, getElementById: element, querySelectorAll: () => [] });
  globalThis.addEventListener = () => {};
  const waiting = [];
  globalThis.fetch = () => new Promise(resolve => waiting.push(() => resolve({ ok: true, json: async () => ({ canvases: [], create: false, home: true }) })));
  const arrive = async () => { waiting.shift()(); await new Promise(resolve => setTimeout(resolve)); };
  // The list that is asked for at the start is still on its way when someone opens another canvas.
  home.start({ notice() {} });
  home.stage({ doc: 'b', rev: 1 });
  home.stage({ doc: 'a', rev: 1 });
  await arrive();
  expect(home.on).toBe(false);
  // Asked for and closed again before it came.
  home.show();
  home.hide();
  await arrive();
  expect(home.on).toBe(false);
  home.show();
  home.stage({ doc: 'b', rev: 1 });
  await arrive();
  expect(home.on).toBe(false);
  home.show();
  await arrive();
  expect(home.on).toBe(true);
  home.hide();
});
