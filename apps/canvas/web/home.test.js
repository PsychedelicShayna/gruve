// Run with `bun test web`.
import { expect, test } from 'bun:test';

// What the modules use of a browser.
globalThis.matchMedia = () => ({ matches: true });
globalThis.document = { documentElement: { style: { setProperty() {} }, dataset: {} } };
const { chosen, hint, home, line, pressed, spoken, when } = await import('./home.js');
const { framing } = await import('./preview.js');
const { groups } = await import('./groups.js');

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

// A stand-in for the page, which keeps what Home builds so that a test can read it and click in it.
function page() {
  const element = tag => {
    const names = () => new Set(self.className.split(' ').filter(Boolean));
    const self = {
      tag, className: '', textContent: '', children: [], attributes: {}, dataset: {}, heard: {}, parent: undefined,
      classList: {
        add: name => { self.className = [...names().add(name)].join(' '); },
        remove: name => { self.className = [...names()].filter(other => other !== name).join(' '); },
        toggle: (name, on) => self.classList[on ? 'add' : 'remove'](name),
        contains: name => names().has(name),
      },
      take(nodes) { nodes.forEach(node => { node.remove?.(); node.parent = self; }); return nodes; },
      append(...nodes) { self.children.push(...self.take(nodes)); },
      replaceChildren(...nodes) { self.children.forEach(node => { node.parent = undefined; }); self.children = self.take(nodes); },
      before(...nodes) { self.parent?.children.splice(self.parent.children.indexOf(self), 0, ...self.parent.take(nodes)); },
      remove() { if (self.parent) self.parent.children = self.parent.children.filter(node => node !== self); self.parent = undefined; },
      setAttribute(name, value) { self.attributes[name] = String(value); },
      removeAttribute(name) { delete self.attributes[name]; if (name === 'data-layer') delete self.dataset.layer; },
      addEventListener(type, listener) { self.heard[type] = listener; },
      click() { return self.heard.click?.(); },
      scrollIntoView() { self.broughtIntoView = true; },
      all(test) { return self.children.flatMap(node => [...(test(node) ? [node] : []), ...node.all(test)]); },
      querySelector(wanted) { return self.all(node => node.tag === wanted)[0] ?? null; },
    };
    return self;
  };
  const body = element('body');
  const talk = element('div'), words = Object.assign(element('textarea'), { value: '' });
  body.append(talk);
  Object.assign(document, { createElement: element, getElementById: id => ({ talk, words })[id], querySelectorAll: () => [], activeElement: words });
  const keys = [];
  globalThis.addEventListener = (type, listener) => { if (type === 'keydown') keys.push(listener); };
  const said = [], filled = [];
  return {
    body, words, said, filled,
    start: () => home.start({ notice: text => said.push(text), fill: text => words.value === '' && Boolean(filled.push(text)) }),
    layer: () => body.children[0],
    /** What a person reads and can press, without what a test has no use for. */
    seen(node = body.children[0]) {
      const { tag, className, attributes, disabled, children } = node;
      return { tag, ...(className && { className }), ...(node.textContent && { text: node.textContent }), ...(Object.keys(attributes).length && { attributes }), ...(disabled && { disabled }), ...(children.length && { children: children.map(child => this.seen(child)) }) };
    },
    tiles: () => body.all(node => node.classList.contains('tile') && !node.classList.contains('new')),
    chips: () => body.all(node => node.classList.contains('chip')),
    key: key => keys.at(-1)({ key, preventDefault() {}, stopImmediatePropagation() {} }),
  };
}

/** A server that has these canvases and these groups, or none of the groups' routes when `sorted` is undefined. */
function server(list, sorted) {
  const asked = [];
  groups.forget();
  globalThis.fetch = async (path, { method = 'GET', body } = {}) => {
    asked.push([method, path, ...(body ? [body] : [])]);
    if (path === '/groups') return sorted ? { ok: true, status: 200, json: async () => ({ save: true, problem: null, groups: sorted() }) } : { ok: false, status: 404 };
    return { ok: true, status: 200, json: async () => list };
  };
  return asked;
}
const settle = () => new Promise(resolve => setTimeout(resolve));

test('a list that arrives after Home was closed or another canvas came does not bring it back', async () => {
  const waiting = [];
  server();
  const answer = fetch;
  globalThis.fetch = (path, given) => (path === '/groups' ? answer(path, given) : new Promise(resolve => waiting.push(() => resolve({ ok: true, json: async () => ({ canvases: [], create: false, home: true }) }))));
  const arrive = async () => { waiting.shift()(); await settle(); };
  // The list that is asked for at the start is still on its way when someone opens another canvas.
  page().start();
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

const library = () => ({
  active: 'a', home: false, create: true,
  canvases: [
    { id: 'a', n: 1, title: 'Sign-up', changed: 0, kinds: ['board'] },
    { id: 'b', n: 2, title: 'Budget 2027', changed: 0, kinds: ['chart'] },
    { id: 'c', n: 3, title: 'Travel', changed: 0, kinds: [] },
    { id: 'd', title: 'Form', changed: 0, problem: 'damaged' },
  ],
});
const two = () => [{ id: 'g-1', name: 'Budget', canvases: ['c', 'a'] }, { id: 'g-2', name: 'Plans', canvases: [] }];

test('without groups Home is built as it always was, with the experiment and without it', async () => {
  const picture = async sorted => {
    const made = page();
    server(library(), sorted);
    made.start();
    await home.show();
    const seen = made.seen();
    home.hide();
    return seen;
  };
  const [off, none] = [await picture(), await picture(() => [])];
  expect(none).toEqual(off);
  const tile = (className, picture, n, title, under, more = {}) => ({
    tag: 'button', className, ...more,
    children: [{ tag: 'span', className: 'picture', ...(picture && { text: picture }) }, { tag: 'span', className: 'about', children: [{ tag: 'span', className: 'n', ...(n && { text: n }) }, { tag: 'span', className: 'what', children: [{ tag: 'b', text: title }, { tag: 'small', text: under }] }] }],
  });
  const day = when(0);
  expect(off).toEqual({
    tag: 'div', className: 'on', attributes: { 'aria-label': 'Canvases' },
    children: [
      { tag: 'header', children: [{ tag: 'h2', text: 'Canvases' }, { tag: 'p', text: 'Say “open two” or “new canvas”' }] },
      {
        tag: 'div', className: 'tiles',
        children: [
          tile('tile open', 'board', '1', 'Sign-up', `${day} · board · open now`, { attributes: { 'aria-label': 'Open 1, Sign-up' } }),
          tile('tile', 'chart', '2', 'Budget 2027', `${day} · chart`, { attributes: { 'aria-label': 'Open 2, Budget 2027' } }),
          tile('tile', '', '3', 'Travel', `${day} · empty`, { attributes: { 'aria-label': 'Open 3, Travel' } }),
          tile('tile', '', '', 'Form', 'cannot be opened', { attributes: { 'aria-label': 'Form, cannot be opened' }, disabled: true }),
          tile('tile new', '+', '', 'New canvas', 'say “new canvas”'),
        ],
      },
    ],
  });
});

test('without the experiment a click on a tile opens it, and an arrow is not a key of Home', async () => {
  const made = page(), asked = server(library());
  made.start();
  await home.show();
  made.key('ArrowRight');
  expect(made.chips()).toEqual([]);
  made.tiles()[1].click();
  await settle();
  expect(asked.at(-1)).toEqual(['POST', '/canvases/b/open']);
  expect(home.on).toBe(false);
});

test('the canvases stand under their groups with the numbers of the library, and an empty group says so', async () => {
  const made = page();
  server(library(), two);
  made.start();
  await home.show();
  const [, budget, plans, heading, rest] = made.seen().children;
  expect([budget.className, budget.children[0]]).toEqual(['group', { tag: 'h3', text: 'Budget', children: [{ tag: 'small', text: '2' }] }]);
  expect(budget.children[1].className).toBe('tiles');
  expect(plans.children).toEqual([{ tag: 'h3', text: 'Plans', children: [{ tag: 'small', text: '0' }] }, { tag: 'p', className: 'none', text: 'Nothing here yet' }]);
  expect(heading).toEqual({ tag: 'h3', text: 'Ungrouped' });
  expect(rest.className).toBe('tiles');
  expect(made.tiles().map(tile => tile.attributes['aria-label'])).toEqual(['Open 3, Travel', 'Open 1, Sign-up', 'Open 2, Budget 2027', 'Form, cannot be opened']);
  // The number that is said or pressed is the library's, wherever the tile stands.
  expect(pressed({ key: '3' }, { on: true, typed: '', canvases: library().canvases, picking: { rows: [], at: -1, columns: 1 } })).toEqual({ open: 'c' });
  home.hide();
});

test('a click chooses a tile, its chips put it into a group or take it out, and a second click opens it', async () => {
  const made = page();
  let sorted = two();
  const asked = server(library(), () => sorted);
  made.start();
  await home.show();
  expect(made.chips()).toEqual([]);
  // Travel is in Budget and not in Plans.
  made.tiles()[0].click();
  expect(made.tiles().map(tile => tile.classList.contains('picked'))).toEqual([true, false, false, false]);
  expect(made.chips().map(chip => [chip.textContent, chip.attributes['aria-pressed']])).toEqual([['Open', undefined], ['Budget', 'true'], ['Plans', 'false'], ['New group', undefined]]);
  expect(home.on).toBe(true);
  sorted = [{ ...two()[0] }, { ...two()[1], canvases: ['c'] }];
  made.chips()[2].click();
  await settle();
  expect(asked.at(-1)).toEqual(['POST', '/groups', JSON.stringify({ do: 'add', group: 'g-2', canvas: 'c' })]);
  // It stands in both groups now, and stays chosen where it was.
  expect(made.tiles().map(tile => [tile.attributes['aria-label'], tile.classList.contains('picked')])).toEqual([['Open 3, Travel', true], ['Open 1, Sign-up', false], ['Open 3, Travel', false], ['Open 2, Budget 2027', false], ['Form, cannot be opened', false]]);
  // The tiles were built anew, and the chosen one may stand elsewhere now: it is kept where the person can see it.
  expect(made.tiles().map(tile => Boolean(tile.broughtIntoView))).toEqual([true, false, false, false, false]);
  made.chips()[1].click();
  await settle();
  expect(asked.at(-1)).toEqual(['POST', '/groups', JSON.stringify({ do: 'remove', group: 'g-1', canvas: 'c' })]);
  made.tiles()[0].click();
  await settle();
  expect(asked.at(-1)).toEqual(['POST', '/canvases/c/open']);
  expect(home.on).toBe(false);
  expect(made.chips()).toEqual([]);
});

test('a new group is named in the words, and the chosen canvas goes into it when it is there', async () => {
  const made = page();
  let sorted = two();
  const asked = server(library(), () => sorted);
  made.start();
  await home.show();
  made.tiles()[2].click();
  // Words that stand there already are not written over, and the person is told.
  made.words.value = 'add a card';
  made.chips().at(-1).click();
  expect([made.filled, made.said.length]).toEqual([[], 1]);
  made.words.value = '';
  made.chips().at(-1).click();
  expect(made.filled).toEqual(['new canvas group']);
  const type = text => { made.words.value = text; made.words.heard.input(); };
  const send = () => { made.words.value = ''; };
  const posts = () => asked.filter(([method]) => method === 'POST');
  const make = (id, name) => { sorted = [...sorted, { id, name, canvases: [] }]; groups.hear({ type: 'groups', changed: true, made: id }); return settle(); };
  type('New canvas group  Later, please');
  send();
  // A change that made no group is not the one that is waited for.
  groups.hear({ type: 'groups', changed: true });
  await settle();
  expect(posts()).toEqual([]);
  await make('g-3', 'Later');
  expect(posts()).toEqual([['POST', '/groups', JSON.stringify({ do: 'add', group: 'g-3', canvas: 'b' })]]);
  expect(made.chips().map(chip => chip.textContent)).toEqual(['Open', 'Budget', 'Plans', 'Later', 'New group']);
  // Only once: the next group that is made is not this tile's.
  await make('g-4', 'Later');
  expect(posts().length).toBe(1);
  // Nor is it the tile's that was chosen before another one: whoever makes the next group, that canvas stays out.
  made.tiles()[0].click();
  made.chips().at(-1).click();
  type('new canvas group Trips');
  send();
  made.tiles()[1].click();
  await make('g-5', 'Trips');
  expect(posts().length).toBe(1);
  // A group that is made while the sentence still stands in the words is not the one being named: it waits on.
  made.chips().at(-1).click();
  type('Please new  canvas group Budget');
  await make('g-6', 'Budget');
  expect(posts().length).toBe(1);
  // The sentence is sent and refused, as that name is taken. A group that someone else makes then is not this tile's.
  send();
  await make('g-7', 'Elsewhere');
  expect(posts().length).toBe(1);
  // Nor is one that is made before any name stood in the words.
  made.chips().at(-1).click();
  await make('g-8', 'Unnamed');
  expect(posts().length).toBe(1);
  // The group with the name that was sent is.
  made.words.value = '';
  made.chips().at(-1).click();
  type('new canvas group Travel Plans.');
  send();
  await make('g-9', 'Travel Plans');
  expect(posts().at(-1)).toEqual(['POST', '/groups', JSON.stringify({ do: 'add', group: 'g-9', canvas: 'a' })]);
  home.hide();
});

test('the arrows choose a tile and Enter opens it, only from the empty words', async () => {
  const made = page();
  const asked = server(library(), two);
  made.start();
  await home.show();
  const chosen = () => made.tiles().findIndex(tile => tile.classList.contains('picked'));
  made.key('ArrowRight');
  made.key('ArrowRight');
  expect(chosen()).toBe(1);
  made.words.value = 'add';
  made.key('ArrowRight');
  made.key('Enter');
  await settle();
  expect([chosen(), home.on]).toEqual([1, true]);
  made.words.value = '';
  document.activeElement = undefined;
  made.key('ArrowRight');
  expect(chosen()).toBe(1);
  document.activeElement = made.words;
  made.key('Enter');
  await settle();
  expect(asked.at(-1)).toEqual(['POST', '/canvases/a/open']);
  const picking = { rows: [{ id: 'a', n: 1, section: 0 }, { id: 'd', section: 1, problem: 'damaged' }], at: 0, columns: 2 };
  const state = { on: true, typed: '', canvases: [], picking };
  expect(pressed({ key: 'ArrowDown' }, state)).toEqual({ pick: 1 });
  expect(pressed({ key: 'ArrowDown' }, { ...state, above: true })).toBeUndefined();
  expect(pressed({ key: 'ArrowDown', shiftKey: true }, state)).toBeUndefined();
  expect(pressed({ key: 'Enter' }, state)).toEqual({ open: 'a' });
  // A canvas that cannot be opened is not opened, and nothing is chosen where there is nothing.
  expect(pressed({ key: 'Enter' }, { ...state, picking: { ...picking, at: 1 } })).toBe('nothing');
  expect(pressed({ key: 'Enter' }, { ...state, picking: { ...picking, at: -1 } })).toBeUndefined();
  expect(pressed({ key: 'ArrowDown' }, { ...state, picking: { rows: [], at: -1, columns: 2 } })).toBe('nothing');
  // Without the experiment these keys are not Home's.
  expect(pressed({ key: 'ArrowDown' }, { ...state, picking: undefined })).toBeUndefined();
  expect(pressed({ key: 'Enter' }, { ...state, picking: undefined })).toBeUndefined();
});
