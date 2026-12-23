// Run with `bun test web`.
import { expect, test } from 'bun:test';
import { mentions } from './mentions.js';

const things = [
  { key: 'a', n: 1, name: 'Order the candles', id: 'candles' },
  { key: 'b', n: 2, name: 'Order the cake', id: 'cake' },
  { key: 'c', n: 3, name: 'Fri', id: 'x1' },
  { key: 'd', n: 4, name: '', id: 'rain-barrel' },
  { key: 'e', n: 14, name: 'To do', id: 'todo' },
];
const keys = text => mentions(text, things).map(m => m.key).join('');

test('a thing is known by its name, a word only it has, or its number', () => {
  expect(keys('Tom brings the candle.')).toBe('a');
  expect(keys('We still have to order things.')).toBe('');
  expect(keys("Number two and #14, but not 3.")).toBe('be');
  expect(keys('Move it to the to do column.')).toBe('e');
});

test('spoken and written forms match', () => {
  expect(keys('Friday was long.')).toBe('c');
  expect(keys("The barrel's full.")).toBe('d');
});

test('a mention ends where its last word does', () => {
  expect(mentions('Then the cake!', things)).toEqual([{ key: 'b', end: 13 }]);
});

test('words that are in several names, or in long texts, mean nothing', () => {
  const two = [{ key: 'a', name: 'Green tea' }, { key: 'b', name: 'Black tea' }, { key: 'c', name: 'It rained on every single day of our holiday in Greece' }];
  expect(mentions('Tea on a holiday, black tea.', two).map(m => m.key)).toEqual(['b', 'b']);
});
