// Run with `bun test web`.
import { expect, test } from 'bun:test';
import { hands, toPage } from './page-hands.js';

test('a point of the window maps to the point of the page that is drawn there', () => {
  // A page of 960 by 600 points drawn twice as large, 100 pixels from the left and 50 from the top.
  const rect = [100, 50, 1920, 1200], size = [960, 600];
  expect(toPage([100, 50], rect, size)).toEqual([0, 0]);
  expect(toPage([1060, 650], rect, size)).toEqual([480, 300]);
  expect(toPage([2020, 1250], rect, size)).toEqual([960, 600]);
});

test('skeleton: taking the hands reveals the page, and a lost connection leaves nothing held', () => {
  const asked = [];
  hands.take({ reveal: name => asked.push(name) }, 'docs');
  expect(asked).toEqual(['docs']);
  Object.assign(hands, { page: 'docs', lease: 7 });
  hands.lost({});
  expect([hands.page, hands.lease]).toEqual([null, null]);
});
