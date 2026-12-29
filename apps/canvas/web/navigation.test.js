// Run with `bun test web`.
import { expect, test } from 'bun:test';

// What the modules use of a browser: elements that keep what they are given, and nothing that draws.
const element = () => ({
  children: [], dataset: {}, attributes: {}, className: '',
  classList: { names: new Set(), add(name) { this.names.add(name); }, remove(name) { this.names.delete(name); }, toggle(name, on) { if (on) this.names.add(name); else this.names.delete(name); } },
  append(...all) { this.children.push(...all); }, replaceChildren(...all) { this.children = all; }, before() {},
  setAttribute(name, value) { this.attributes[name] = value; }, removeAttribute(name) { delete this.dataset[name === 'data-layer' ? 'layer' : name]; },
  heard: {}, addEventListener(type, listener) { this.heard[type] = listener; },
});
globalThis.matchMedia = () => ({ matches: true });
globalThis.document = { documentElement: { style: { setProperty() {} }, dataset: {} }, createElement: tag => { const made = Object.assign(element(), { tag }); all.push(made); return made; }, getElementById: id => (id === 'words' ? words : element()), querySelectorAll: () => layers };
const layers = [], all = [], keys = [];
// The words, empty and with the focus in them, as when a person talks.
const words = Object.assign(element(), { value: '' });
document.activeElement = words;
globalThis.addEventListener = (type, listener) => { if (type === 'keydown') keys.push(listener); };
const fetched = [];
// The canvas runs without groups until a test gives it some: then `/groups` is not there, as on a canvas without them.
let grouped;
globalThis.fetch = async (path, options) => {
  fetched.push([path, options?.method || 'GET']);
  if (path === '/groups') return grouped ? { ok: true, status: 200, json: async () => ({ save: true, problem: null, groups: grouped }) } : { ok: false, status: 404 };
  return { ok: true, json: async () => ({ canvases: library }) };
};
const { navigation, line, pressed, rows } = await import('./navigation.js');
const { groups } = await import('./groups.js');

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
  expect(fetched.every(([path]) => path === '/go/canvases' || path === '/groups')).toBe(true);
  // Whether there are groups is asked once, and a canvas without them is not asked again.
  expect(fetched.filter(([path]) => path === '/groups').length).toBe(1);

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

// What the switcher shows, as a person reads it: every heading, name of a group, line and row.
const panel = () => all.findLast(made => made.id === 'switcher');
const read = () => panel().children.flatMap(part => (part.className === 'filter'
  ? [part.children.map(name => (name.attributes['aria-pressed'] === 'true' ? `[${name.textContent}]` : name.textContent)).join(' ')]
  : [part.tag === 'button' ? part.children.map(child => child.textContent).filter(Boolean).join(' ') : part.textContent + part.children.map(child => child.textContent).join('')]));
const key = (name, more = {}) => {
  const event = { key: name, stopped: false, preventDefault() {}, stopImmediatePropagation() { this.stopped = true; }, ...more };
  // Every start listens anew, and the page starts once: the last one is the page's.
  keys.at(-1)(event);
  return event.stopped;
};
const settle = () => new Promise(resolve => setTimeout(resolve));
const filterOf = () => panel().children.find(part => part.className === 'filter');

test('the line of groups reads All and then every group, and is not there without a group or another canvas', () => {
  const known = [{ id: 'g-1', name: 'Budget', canvases: ['trip'] }, { id: 'g-2', name: 'Travel', canvases: [] }];
  expect(line(known, null)).toEqual([{ id: null, name: 'All', on: true }, { id: 'g-1', name: 'Budget', on: false }, { id: 'g-2', name: 'Travel', on: false }]);
  expect(line(known, 'g-2').map(name => name.on)).toEqual([false, false, true]);
  // A group that is gone is not shown: then it is all of them.
  expect(line(known, 'g-9').map(name => name.on)).toEqual([true, false, false]);
  expect(line([], null)).toEqual([]);
  expect(line(known, null, false)).toEqual([]);
});

test('left and right turn the line only where it is, from the empty words, and not under a question', () => {
  const open = { on: true, typed: '', line: true };
  expect(pressed({ key: 'ArrowRight' }, open)).toEqual({ turn: 1 });
  expect(pressed({ key: 'ArrowLeft' }, open)).toEqual({ turn: -1 });
  // Without groups the keys are not the switcher's, as before there were any.
  expect(pressed({ key: 'ArrowRight' }, { ...open, line: false })).toBeUndefined();
  for (const key of ['ArrowLeft', 'ArrowRight']) {
    expect(pressed({ key }, { ...open, typed: 'budget ' })).toBeUndefined();
    expect(pressed({ key }, { ...open, focused: false })).toBeUndefined();
    expect(pressed({ key }, { ...open, on: false })).toBeUndefined();
    expect(pressed({ key }, { ...open, above: true })).toBeUndefined();
    expect(pressed({ key, shiftKey: true }, open)).toBeUndefined();
  }
  // With Alt they still go back and forward.
  expect(pressed({ key: 'ArrowLeft', altKey: true }, open)).toBe('back');
});

test('a group is shown whole, and all canvases only as far as they were used last', () => {
  const many = Array.from({ length: 9 }, (_, i) => ({ id: `c${i}`, n: i + 1, title: `Canvas ${i}` }));
  expect(rows({ surfaces: [], doc: 'c0' }, many).filter(row => row.kind === 'canvas').length).toBe(4);
  const whole = rows({ surfaces: [{ id: 'a' }], doc: 'c0' }, many, true).filter(row => row.kind === 'canvas');
  expect(whole.map(row => row.n)).toEqual([2, 3, 4, 5, 6, 7, 8, 9]);
});

test('without groups the switcher is what it was', async () => {
  navigation.close();
  navigation.stage(stage(['a']));
  navigation.open();
  await settle();
  expect(read()).toEqual(['On this canvasSay “open two”, or press its number', '1 Form board', '2 Budget chart', '3 Untitled board', 'Other canvases', '4 Trip canvas', '5 Plan canvas', 'All canvases say “home”']);
  expect(panel().children.map(part => part.tag)).toEqual(['h3', 'button', 'button', 'button', 'h3', 'button', 'button', 'button']);
  // Left and right are nobody's keys here.
  expect(key('ArrowRight')).toBe(false);
  expect(navigation.filter).toBe(null);
  navigation.close();
});

test('the switcher shows one group at a time, with its own running numbers, and all again when it is opened anew', async () => {
  const done = [];
  navigation.start({ open: id => done.push(['open', id]), notice: text => done.push(['notice', text]) });
  grouped = [{ id: 'g-1', name: 'Budget', canvases: ['plan', 'main'] }, { id: 'g-2', name: 'Travel', canvases: [] }];
  groups.forget();
  navigation.stage(stage(['a']));
  navigation.open();
  await settle();
  expect(read().slice(4)).toEqual(['Other canvases← → change the group', '[All] Budget Travel', '4 Trip canvas', '5 Plan canvas', 'All canvases say “home”']);

  // Right shows Budget: Plan is the fourth row now, and the open canvas is not among them.
  expect(key('ArrowRight')).toBe(true);
  expect(navigation.filter).toBe('g-1');
  expect(read().slice(4)).toEqual(['Other canvases← → change the group', 'All [Budget] Travel', '4 Plan canvas', 'All canvases say “home”']);
  // A group with nothing to go to says so, and the line stays to leave it by.
  key('ArrowRight');
  expect(read().slice(4)).toEqual(['Other canvases← → change the group', 'All Budget [Travel]', 'No other canvas in this group.']);
  // It stops at both ends.
  key('ArrowRight');
  expect(navigation.filter).toBe('g-2');
  for (let i = 0; i < 4; i++) key('ArrowLeft');
  expect(navigation.filter).toBe(null);

  // Not while something is typed, not from another field, and not under a question.
  words.value = 'budget';
  expect(key('ArrowRight')).toBe(false);
  words.value = '';
  document.activeElement = null;
  expect(key('ArrowRight')).toBe(false);
  document.activeElement = words;
  layers.push({ dataset: { layer: '40' } });
  expect(key('ArrowRight')).toBe(false);
  // A click that still gets through under a question chooses nothing either.
  filterOf().children[1].heard.click();
  expect(navigation.filter).toBe(null);
  layers.length = 0;

  // Every name is a target: a click shows that group, and the number that is said means the row as it stands there.
  filterOf().children[1].heard.click();
  expect(navigation.filter).toBe('g-1');
  expect(navigation.said('open five')).toBe(true);
  expect(done).toEqual([['notice', 'There is no 5 in the switcher.']]);
  expect(key('4')).toBe(true);
  expect(done.slice(1)).toEqual([['open', 'plan']]);

  // It was closed by going there, and comes up on all canvases again.
  expect([navigation.isOpen, navigation.filter]).toEqual([false, null]);
  navigation.open();
  await settle();
  expect(read()[5]).toBe('[All] Budget Travel');
  key('ArrowRight');
  key('Escape');
  expect([navigation.isOpen, navigation.filter]).toEqual([false, null]);
});

test('groups that change elsewhere renew the line, and never the rows of the group a person is looking at', async () => {
  grouped = [{ id: 'g-1', name: 'Budget', canvases: ['plan', 'trip'] }];
  navigation.open();
  await settle();
  // On all canvases a new group joins the line.
  grouped = [...grouped, { id: 'g-2', name: 'Travel', canvases: ['trip'] }];
  groups.hear({ changed: true });
  await settle();
  expect(read()[5]).toBe('[All] Budget Travel');

  key('ArrowRight');
  expect(read().slice(5)).toEqual(['All [Budget] Travel', '4 Trip canvas', '5 Plan canvas', 'All canvases say “home”']);
  // Trip leaves Budget in another window: the rows and their numbers stay until the line is turned.
  grouped = [{ id: 'g-1', name: 'Budget', canvases: ['plan'] }, grouped[1]];
  groups.hear({ changed: true });
  await settle();
  expect(read().slice(5)).toEqual(['All [Budget] Travel', '4 Trip canvas', '5 Plan canvas', 'All canvases say “home”']);
  key('ArrowRight');
  await settle();
  key('ArrowLeft');
  expect(read().slice(5)).toEqual(['All [Budget] Travel', '4 Plan canvas', 'All canvases say “home”']);

  // The group that is shown is deleted meanwhile: turning away from it finds all canvases, and no group that is gone.
  grouped = [grouped[1]];
  groups.hear({ changed: true });
  await settle();
  key('ArrowLeft');
  await settle();
  expect(read()[5]).toBe('[All] Travel');
  navigation.close();
  // A closed switcher does not listen.
  const asked = fetched.length;
  groups.hear({ changed: true });
  await settle();
  expect(fetched.length).toBe(asked);
});
