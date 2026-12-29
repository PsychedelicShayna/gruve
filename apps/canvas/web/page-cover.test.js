// Run with `bun test web`.
import { expect, test } from 'bun:test';
import { coverHere, escape, mayDraw, merged } from './page-cover.js';

test('a picture is drawn only for an uncovered page in the generation it was taken under', () => {
  const known = { generation: 2, covered: false };
  expect(mayDraw(known, { generation: 2 })).toBe(true);
  expect(mayDraw(known, { generation: 1 })).toBe(false);
  expect(mayDraw({ ...known, covered: true }, { generation: 2 })).toBe(false);
  expect(mayDraw(undefined, { generation: 0 })).toBe(false);
});

test('what was covered here stays covered until the server has caught up', () => {
  const known = { generation: 2, covered: false };
  coverHere(known);
  expect(mayDraw(known, { generation: 2 })).toBe(false);
  // A state from before the cover arrives late: it uncovers nothing.
  const late = merged(known, { generation: 2, covered: false });
  expect(late.covered).toBe(true);
  // The cover has arrived, and then the page is revealed again.
  expect(merged(late, { generation: 3, covered: true }).covered).toBe(true);
  const again = merged(late, { generation: 3, covered: false });
  expect(mayDraw(again, { generation: 3 })).toBe(true);
  expect(mayDraw(again, { generation: 2 })).toBe(false);
});

test('Escape covers the pages unless something above them is open', () => {
  const covered = [], open = [];
  const where = { document: { querySelectorAll: () => open } };
  const pages = { revealed: true, cover: () => covered.push('all') };
  const press = key => {
    const event = { key, stopped: false, preventDefault() {}, stopImmediatePropagation() { this.stopped = true; } };
    return [escape(pages, event, where), event.stopped];
  };
  expect(press('a')).toEqual([false, false]);
  open.push({ dataset: { layer: '30' } });
  expect(press('Escape')).toEqual([false, false]);
  open[0].dataset.layer = '10';
  expect(press('Escape')).toEqual([true, true]);
  expect(covered).toEqual(['all']);
  pages.revealed = false;
  expect(press('Escape')).toEqual([false, false]);
});
