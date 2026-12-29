// Run with `bun test web`.
import { expect, test } from 'bun:test';
import { awaited, framing } from './preview.js';

const image = asset => ({ shape: 'image', asset, rect: [0, 0, 10, 10] });

test('a small picture waits for the pictures in it that are still on their way, each once', () => {
  const scene = { nodes: [{ shapes: [image('a'), { shape: 'text' }] }, { shapes: [image('b'), image('a'), image('c')] }] };
  // `a` is on its way, `b` is there and `c` cannot be had: only `a` is worth drawing again for.
  const state = hash => ({ a: null, b: {}, c: false })[hash];
  expect(awaited(scene, state)).toEqual(['a']);
  expect(awaited({ nodes: [{ shapes: [{ shape: 'rect' }] }] }, state)).toEqual([]);
  expect(awaited({}, state)).toEqual([]);
});

test('the camera stands off so far that everything is in the small picture, and no closer than is good', () => {
  expect(framing([0, 0, 584, 344], 320, 200)).toEqual({ x: 292, y: 172, zoom: 0.5 });
  expect(framing([10, 10, 20, 20], 320, 200).zoom).toBe(1.3);
});
