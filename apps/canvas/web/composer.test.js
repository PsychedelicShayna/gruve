import { expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';

// The page has no layout engine under test, so these hold the two facts the layout rests on: the dock with its buttons
// stands in the row of the words, and neither of them is placed or sized against the window.
const read = name => readFileSync(new URL(name, import.meta.url), 'utf8');
const page = read('./index.html'), style = read('./style.css'), dockStyle = read('./controls.css');
const rule = (selector, sheet = style) => sheet.split('\n').find(line => line.startsWith(`${selector} {`)) ?? '';

test('the dock with the button that listens stands in the row of the words, before them', () => {
  const from = page.indexOf('<div id="composer">'), dock = page.indexOf('id="dock"'), words = page.indexOf('id="words"');
  expect(from).toBeGreaterThan(-1);
  expect(dock).toBeGreaterThan(from);
  expect(words).toBeGreaterThan(dock);
  expect(words).toBeLessThan(page.indexOf('id="fuse"'));
  // No button stands anywhere else: the one that listened is a button of the dock now.
  expect(page).not.toContain('id="call"');
});

test('the dock takes its room from the row and is not laid over the page, whatever its buttons say', () => {
  expect(rule('#dock', dockStyle)).not.toBe('');
  expect(rule('#dock', dockStyle)).not.toMatch(/position:\s*(fixed|absolute)/);
  expect(rule('#dock', dockStyle)).toContain('flex: none');
  for (const line of dockStyle.split('\n').filter(line => line.includes('.dock-button'))) expect(line).not.toMatch(/position:\s*(fixed|absolute)/);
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
