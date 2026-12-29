import { expect, test } from 'bun:test';
import { sourceAt } from './embed.js';

/** A view with a card at the left and an embed at the right, each 100 wide, which is hit like the painter does. */
const view = embeds => ({
  embeds,
  hit: x => (x < 0 ? null : x < 100 ? { key: 'a', thing: 'a' } : x < 200 ? { key: 'e', thing: 'e' } : null),
});

test('a point on an embed gives the surface it shows', () => {
  expect(sourceAt(view({ e: 'spend' }), 150, 10)).toBe('spend');
});

test('a card, empty canvas and a view without embeds give nothing', () => {
  expect(sourceAt(view({ e: 'spend' }), 50, 10)).toBe(null);
  expect(sourceAt(view({ e: 'spend' }), 500, 10)).toBe(null);
  expect(sourceAt(view(undefined), 150, 10)).toBe(null);
  expect(sourceAt(undefined, 150, 10)).toBe(null);
});

test('a thing named like something every object has is not an embed', () => {
  const odd = { embeds: {}, hit: () => ({ key: 'toString', thing: 'toString' }) };
  expect(sourceAt(odd, 0, 0)).toBe(null);
});
