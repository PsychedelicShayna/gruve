// Run with `bun test web`.
import { expect, test } from 'bun:test';
import { Lists, first, shows } from './windows.js';

test('the server is told which numbered list shows, and the canvases of Home by their numbers', () => {
  const home = { on: false, numbered: [[1, 'a'], [2, 'b']] }, switcher = { isOpen: false };
  expect(shows({ home, switcher })).toEqual({ type: 'listed', canvases: [[1, 'a'], [2, 'b']] });
  // A window that was never shown Home has no such list.
  expect(shows({ home: { on: false, numbered: [] }, switcher })).toEqual({ type: 'listed' });
  home.on = true;
  expect(shows({ home, switcher })).toEqual({ type: 'listed', list: 'home', canvases: [[1, 'a'], [2, 'b']] });
  home.on = false;
  switcher.isOpen = true;
  expect(shows({ home, switcher })).toEqual({ type: 'listed', list: 'switcher', canvases: [[1, 'a'], [2, 'b']] });
});

test('a list is told when it comes, changes or goes, and again to a new connection', () => {
  const sent = [], home = { on: false, numbered: [[1, 'a']] }, switcher = { isOpen: false };
  let open = true;
  const lists = new Lists(message => open && sent.push(message) > 0, { home, switcher });
  lists.look();
  lists.look();
  expect(sent).toEqual([{ type: 'listed', canvases: [[1, 'a']] }]);
  home.on = true;
  lists.look();
  // The same list with another canvas in it is another list.
  home.numbered = [[1, 'b'], [2, 'a']];
  lists.look();
  lists.look();
  expect(sent.slice(1)).toEqual([
    { type: 'listed', list: 'home', canvases: [[1, 'a']] },
    { type: 'listed', list: 'home', canvases: [[1, 'b'], [2, 'a']] },
  ]);
  // What could not be sent is still owed.
  open = false;
  home.on = false;
  lists.look();
  expect(sent.length).toBe(3);
  open = true;
  lists.look();
  expect(sent[3]).toEqual({ type: 'listed', canvases: [[1, 'b'], [2, 'a']] });
  // A new connection is told the canvases of the list that was shown last, though Home is closed.
  lists.forget();
  expect(sent[4]).toEqual({ type: 'listed', canvases: [[1, 'b'], [2, 'a']] });
});

test('a word that every window is told is carried out by the first one only', () => {
  const kept = new Map(), store = { getItem: name => kept.get(name) ?? null, setItem: (name, value) => kept.set(name, value) };
  expect(first(store, 'theme.said', 100)).toBe(true);
  // The copy of another window, which comes late.
  expect(first(store, 'theme.said', 100)).toBe(false);
  // An older word that was on its way while a newer one was carried out.
  expect(first(store, 'theme.said', 99)).toBe(false);
  expect(first(store, 'theme.said', 101)).toBe(true);
  // Without a number it is this window's own.
  expect(first(store, 'theme.said')).toBe(true);
  expect(kept.get('theme.said')).toBe('101');
});
