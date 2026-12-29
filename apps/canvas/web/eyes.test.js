// Run with `bun test web`.
import { expect, test } from 'bun:test';
import { LONGEST, answer, base64 } from './eyes.js';

const scene = { bounds: [0, 0, 10, 10], nodes: [] };
const request = (more = {}) => ({ type: 'render', id: 7, surface: 's', scene, options: { crop: [0, 0, 200, 100], padding: 0, width: 1000, height: 500, format: 'png' }, ...more });
const png = (text = 'picture') => new Blob([text], { type: 'image/png' });

test('a request is drawn as it says and the picture is sent back', async () => {
  const sent = [], drawn = [];
  const render = async (...asked) => { drawn.push(asked); return png(); };
  expect(await answer(request(), m => sent.push(m), render, () => 'dark')).toBe(true);
  expect(drawn).toEqual([[scene, { crop: [0, 0, 200, 100], padding: 0, width: 1000, height: 500, format: 'png' }]]);
  expect(sent).toEqual([{ type: 'rendered', id: 7, mime: 'image/png', data: btoa('picture'), width: 1000, height: 500, theme: 'dark' }]);
});

test('bytes of any length become the same letters as in one piece', async () => {
  for (const length of [0, 1, 2, 3, 24_575, 24_576, 24_577, 70_000]) {
    const bytes = Uint8Array.from({ length }, (_, i) => (i * 31) % 256);
    expect(await base64(new Blob([bytes]))).toBe(Buffer.from(bytes).toString('base64'));
  }
});

test('a page that cannot draw says why', async () => {
  const sent = [];
  await answer(request(), m => sent.push(m), async () => { throw new Error('A scene in space has no flat surface to crop.'); });
  expect(sent).toEqual([{ type: 'rendered', id: 7, error: 'A scene in space has no flat surface to crop.' }]);
});

test('a picture that is too long is drawn smaller, and given up after two more tries', async () => {
  const sent = [], sizes = [];
  const long = 'x'.repeat(LONGEST);
  // Smaller than 600 pixels it is short enough.
  const render = async (_, { width, height }) => { sizes.push([width, height]); return png(width < 600 ? 'small' : long); };
  await answer(request(), m => sent.push(m), render);
  expect(sizes).toEqual([[1000, 500], [700, 350], [490, 245]]);
  expect(sent).toEqual([{ type: 'rendered', id: 7, mime: 'image/png', data: btoa('small'), width: 490, height: 245, theme: undefined }]);
  sent.length = 0;
  await answer(request(), m => sent.push(m), async () => png(long));
  expect(sent).toEqual([{ type: 'rendered', id: 7, error: 'The picture is too large to pass on, even when it is drawn smaller.' }]);
});

test('other messages are not for it', async () => {
  const sent = [];
  for (const message of [{ type: 'stage' }, { type: 'rendered', id: 1 }, null]) expect(await answer(message, m => sent.push(m), async () => png())).toBe(false);
  expect(sent).toEqual([]);
});
