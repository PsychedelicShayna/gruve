import { beforeEach, expect, test } from 'bun:test';
import { returned } from './returned.js';

const now = { pointed: [], view: ['second'] };
const first = { text: 'Delete everything here.', pointed: [], view: ['first'] };
const red = { text: 'Make this red.', pointed: [{ surface: 'first', id: 'a' }], view: ['first'] };
beforeEach(() => returned.forget());

test('sentences that came back stay about what they were about, also together', () => {
  [first, red].forEach(part => returned.add(part));
  expect(returned.text).toBe('Delete everything here. Make this red.');
  expect(returned.again(returned.text, now)).toEqual([first, red]);
});

test('what is added after them is about what is there now', () => {
  returned.add(first);
  expect(returned.again(`${first.text} And add a card.`, now)).toEqual([first, { text: 'And add a card.', ...now }]);
});

test('words that were changed, or never came back, are about what is there now', () => {
  returned.add(first);
  for (const text of ['Delete everything.', 'Delete everything here.now', 'No, delete everything here.']) {
    expect(returned.again(text, now)).toEqual([{ text, ...now }]);
  }
  returned.forget();
  expect(returned.again(first.text, now)).toEqual([{ text: first.text, ...now }]);
});

test('they keep their meaning whatever is done to the words after them', () => {
  returned.add(first);
  returned.add(red);
  for (const text of [`${returned.text} `, returned.text, `${returned.text} And ad`, `${returned.text}  And a card.`]) expect([text, returned.isIn(text)]).toEqual([text, true]);
  for (const text of ['', first.text, `${returned.text}x`, 'Delete it. Make this red.']) expect([text, returned.isIn(text)]).toEqual([text, false]);
  returned.forget();
  expect(returned.isIn('')).toBe(false);
});

test('words from another program have no view of their own', () => {
  returned.add({ text: 'Hello.', pointed: [], view: null });
  expect(returned.again('Hello.', now)).toEqual([{ text: 'Hello.', ...now }]);
});

test('words that came back stay when another canvas is opened, without what they pointed at there', () => {
  returned.forget();
  returned.add({ text: 'Make this red.', pointed: [{ surface: 's', id: 'a' }], view: ['s'] });
  returned.moved();
  expect(returned.text).toBe('Make this red.');
  expect(returned.pointed).toEqual([]);
  const now = { pointed: [], view: ['o'] };
  expect(returned.again('Make this red.', now)).toEqual([{ text: 'Make this red.', ...now }]);
  returned.forget();
});
