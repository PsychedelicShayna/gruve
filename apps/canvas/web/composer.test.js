import { expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';

// The page has no layout engine under test, so these hold the two facts the layout rests on: the button stands in the
// row of the words, and neither of them is placed or sized against the window.
const read = name => readFileSync(new URL(name, import.meta.url), 'utf8');
const page = read('./index.html'), style = read('./style.css');
const rule = selector => style.split('\n').find(line => line.startsWith(`${selector} {`)) ?? '';

test('the listening button stands in the row of the words, after them', () => {
  const from = page.indexOf('<div id="composer">'), words = page.indexOf('id="words"'), call = page.indexOf('id="call"');
  expect(from).toBeGreaterThan(-1);
  expect(words).toBeGreaterThan(from);
  expect(call).toBeGreaterThan(words);
  expect(call).toBeLessThan(page.indexOf('id="fuse"'));
});

test('the button takes its room from the row and is not laid over the page', () => {
  expect(rule('#call')).not.toBe('');
  expect(rule('#call')).not.toMatch(/position:\s*(fixed|absolute)/);
  expect(rule('#call')).toContain('flex: none');
});

test('the words give way to their neighbours and are not sized against the window', () => {
  expect(rule('#words')).toContain('min-width: 0');
  expect(rule('#words')).not.toMatch(/\d(vw|vh)\b/);
  expect(rule('#composer')).toContain('display: flex');
  expect(rule('#composer')).toContain('min-width: 0');
  expect(rule('#composer .side')).toContain('flex: 1 1 0');
});

test('the room beside a button lets the pointer through to the canvas', () => {
  expect(rule('#talk')).toContain('pointer-events: none');
  expect(rule('#composer')).not.toContain('pointer-events');
  expect(rule('#composer .side')).not.toContain('pointer-events');
  expect(rule('#composer .side > *')).toContain('pointer-events: auto');
});
