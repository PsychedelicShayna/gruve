// Run with `bun test web`.
import { expect, test } from 'bun:test';

// What the modules use of a browser: elements that keep what they are given, and nothing that draws.
const element = () => ({
  children: [], dataset: {}, attributes: {}, className: '',
  classList: { names: new Set(), add(name) { this.names.add(name); }, remove(name) { this.names.delete(name); }, toggle(name, on) { if (on) this.names.add(name); else this.names.delete(name); } },
  append(...all) { this.children.push(...all); }, replaceChildren(...all) { this.children = all; }, before() {},
  setAttribute(name, value) { this.attributes[name] = value; }, removeAttribute(name) { delete this.dataset[name === 'data-layer' ? 'layer' : name]; },
  addEventListener() {},
});
globalThis.matchMedia = () => ({ matches: true });
globalThis.document = { documentElement: { style: { setProperty() {} }, dataset: {} }, createElement: element, getElementById: element, querySelectorAll: () => layers };
const layers = [];
globalThis.addEventListener = () => {};
const fetched = [];
globalThis.fetch = async (path, options) => { fetched.push([path, options?.method || 'GET']); return { ok: true, json: async () => ({ canvases: library }) }; };
const { navigation, pressed, rows } = await import('./navigation.js');

const surfaces = [{ id: 'a', title: 'Form', module: 'board' }, { id: 'b', title: 'Budget', module: 'chart' }, { id: 'c', title: '', module: 'board' }];
const library = [{ id: 'main', n: 1, title: 'Form' }, { id: 'trip', n: 2, title: 'Trip' }, { id: 'old', problem: 'damaged' }, { id: 'plan', n: 3, title: 'Plan' }];
const stage = (shown, trail = {}, doc = 'main') => ({ doc, surfaces, shown: shown.map(id => ({ id })), trail });

test('the rows are the way back, the surfaces by their numbers, and the other canvases after them', () => {
  const all = rows({ surfaces, shown: ['b'], trail: { back: 'Form', forward: null }, doc: 'main' }, library);
  expect(all.map(row => [row.kind, row.n, row.title])).toEqual([
    ['back', undefined, 'Back to Form'],
    ['surface', 1, 'Form'], ['surface', 2, 'Budget'], ['surface', 3, 'Untitled'],
    ['canvas', 4, 'Trip'], ['canvas', 5, 'Plan'],
    ['home', undefined, 'All canvases'],
  ]);
  expect(all.filter(row => row.current).map(row => row.id)).toEqual(['b']);
});

test('with nowhere to go back to and no other canvas there are only the surfaces', () => {
  expect(rows({ surfaces, shown: ['a'], trail: { back: null }, doc: 'main' }, [library[0]]).map(row => row.kind)).toEqual(['surface', 'surface', 'surface']);
  expect(rows({}, [])).toEqual([]);
});

test('only the canvases used last are named, and all of them are a row away', () => {
  const many = Array.from({ length: 9 }, (_, i) => ({ id: `c${i}`, n: i + 1, title: `Canvas ${i}` }));
  const all = rows({ surfaces: [], shown: [], doc: 'c0' }, many);
  expect(all.map(row => row.id || row.kind)).toEqual(['c1', 'c2', 'c3', 'c4', 'home']);
});

test('Alt and an arrow go back and forward and open the switcher, only from the empty words', () => {
  const state = { on: false, typed: '' };
  expect(pressed({ key: 'ArrowLeft', altKey: true }, state)).toBe('back');
  expect(pressed({ key: 'ArrowRight', altKey: true }, state)).toBe('forward');
  expect(pressed({ key: 'ArrowDown', altKey: true }, state)).toBe('toggle');
  expect(pressed({ key: 'ArrowLeft', altKey: true }, { ...state, typed: 'a word' })).toBeUndefined();
  expect(pressed({ key: 'ArrowLeft', altKey: true }, { ...state, focused: false })).toBeUndefined();
  // Held a little too long, it goes back once, and the rest does not reach the browser's own history.
  expect(pressed({ key: 'ArrowLeft', altKey: true, repeat: true }, state)).toBe('nothing');
  expect(pressed({ key: 'l', altKey: true, repeat: true }, state)).toBeUndefined();
  // A held key that was not ours to begin with stays with the field it is typed in.
  expect(pressed({ key: 'ArrowLeft', altKey: true, repeat: true }, { ...state, typed: 'a word' })).toBeUndefined();
  expect(pressed({ key: 'ArrowLeft' }, state)).toBeUndefined();
  // Not while a question or the settings lie over the canvas, and not behind another list.
  expect(pressed({ key: 'ArrowLeft', altKey: true }, { ...state, above: true })).toBeUndefined();
  expect(pressed({ key: 'ArrowLeft', altKey: true }, { ...state, beside: true })).toBeUndefined();
});

test('a digit, the arrows and Enter choose only while the switcher is open and nothing is typed', () => {
  const list = rows({ surfaces, shown: ['a'], doc: 'main' }, library);
  const open = { on: true, typed: '', rows: list, at: 1 };
  expect(pressed({ key: '2' }, open)).toEqual({ take: list[1] });
  expect(pressed({ key: '4' }, open).take.id).toBe('trip');
  expect(pressed({ key: '9' }, open)).toBe('nothing');
  expect(pressed({ key: 'Enter' }, open)).toEqual({ take: list[1] });
  expect(pressed({ key: 'Enter' }, { ...open, at: -1 })).toBe('nothing');
  expect(pressed({ key: 'ArrowDown' }, open)).toEqual({ move: 1 });
  expect(pressed({ key: 'ArrowUp' }, open)).toEqual({ move: -1 });
  expect(pressed({ key: 'Escape' }, open)).toBe('hide');
  // A digit in the words is a word, and a closed switcher takes no key.
  for (const key of ['2', 'Enter', 'ArrowDown', 'ArrowUp']) {
    expect(pressed({ key }, { ...open, typed: 'budget ' })).toBeUndefined();
    expect(pressed({ key }, { ...open, focused: false })).toBeUndefined();
    expect(pressed({ key }, { ...open, on: false })).toBeUndefined();
  }
  expect(pressed({ key: 'Escape' }, { ...open, on: false })).toBeUndefined();
  // Whatever lies over it gets the keys first.
  expect(pressed({ key: 'Escape' }, { ...open, above: true })).toBeUndefined();
  expect(pressed({ key: '2' }, { ...open, above: true })).toBeUndefined();
});

test('"open two" means a row only while the switcher shows, and going anywhere closes it', async () => {
  const done = [];
  navigation.start({ show: id => done.push(['show', id]), open: id => done.push(['open', id]), home: () => done.push(['home']), notice: text => done.push(['notice', text]) });
  navigation.stage(stage(['a']));
  expect(navigation.said('open two')).toBe(false);
  navigation.open();
  expect(navigation.isOpen).toBe(true);
  await new Promise(resolve => setTimeout(resolve));
  expect(navigation.said('add a card')).toBe(false);
  expect(navigation.said('Open two.')).toBe(true);
  expect(done).toEqual([['show', 'b']]);
  expect(navigation.isOpen).toBe(false);

  navigation.open();
  await new Promise(resolve => setTimeout(resolve));
  expect(navigation.said('open four')).toBe(true);
  expect(navigation.said('open four')).toBe(false);
  navigation.open();
  await new Promise(resolve => setTimeout(resolve));
  expect(navigation.said('open nine')).toBe(true);
  expect(done.slice(1)).toEqual([['open', 'trip'], ['notice', 'There is no 9 in the switcher.']]);

  // "open canvas four" is the canvas with that number here, and a surface is no canvas.
  expect(navigation.said('open canvas four')).toBe(true);
  navigation.open();
  await new Promise(resolve => setTimeout(resolve));
  expect(navigation.said('Open canvas two.')).toBe(true);
  expect(done.slice(3)).toEqual([['open', 'trip'], ['notice', 'There is no canvas 2 in the switcher.']]);
  // However it was transcribed, it is the same row, as the server would read the words.
  expect(navigation.said('Please open canvas five.')).toBe(true);
  expect(done.slice(5)).toEqual([['open', 'plan']]);
  navigation.open();
  await new Promise(resolve => setTimeout(resolve));
  expect(navigation.said('open the canvas four')).toBe(false);
  // Words in another script are words too, and a number with a zero before it is that number.
  expect(navigation.said('open canvas five 明天')).toBe(false);
  expect(navigation.said('open canvas 00')).toBe(false);
  expect(navigation.said('open canvas 05')).toBe(true);
  expect(done.slice(6)).toEqual([['open', 'plan']]);
  navigation.open();
  await new Promise(resolve => setTimeout(resolve));
  // The canvases are listed without the numbers of Home being given out anew.
  expect(fetched.every(([path]) => path === '/go/canvases')).toBe(true);

  // Under a question or the settings nothing is taken, by word or by a click that still gets through.
  layers.push({ dataset: { layer: '40' } });
  const before = done.length;
  // The words are taken all the same, so that they do not go on to open the canvas of a list that is out of sight.
  for (const text of ['open two', 'Open canvas four, please.']) expect(navigation.said(text)).toBe(true);
  expect(navigation.said('add a card')).toBe(false);
  expect([navigation.isOpen, done.length]).toEqual([true, before]);
  layers.length = 0;

  // It stays through a picture of the same view, and closes when the view goes elsewhere, whoever moved it.
  navigation.stage(stage(['a']));
  expect(navigation.isOpen).toBe(true);
  navigation.stage(stage(['b']));
  expect(navigation.isOpen).toBe(false);
  expect(navigation.button.state()).toEqual({ on: false, hidden: false });
});

test('the switcher takes the place of a Home that is still on its way', async () => {
  const { home } = await import('./home.js');
  const hide = home.hide;
  let hidden = 0;
  home.hide = () => { hidden++; hide(); };
  navigation.close();
  // Home is not up yet: its list was asked for and has not come. It must not come up over the switcher.
  expect(home.on).toBeFalsy();
  navigation.open();
  expect(hidden).toBe(1);
  navigation.close();
  home.hide = hide;
});
