// Run with `bun test web`.
import { expect, test } from 'bun:test';

// What the modules use of a browser. Pictures come when the test says so.
const asked = [];
globalThis.Image = class {
  set src(address) { this.address = address; asked.push(this); }
  addEventListener(name, heard) { this[`on${name}`] = heard; }
};
globalThis.matchMedia = () => ({ matches: true });
globalThis.document = { documentElement: { style: { setProperty() {} }, dataset: {} } };
const images = await import('./images.js');
const { setTheme } = await import('./palette.js');
const { DRAW, View } = await import('./painter.js');
setTheme('dark');

const hash = letter => letter.repeat(64);

test('a picture is loaded once, however often it is drawn, and wakes the page when it has come', () => {
  let woken = 0;
  globalThis.addEventListener = () => {};
  images.start({ woke: () => woken++ });
  expect([images.picture(hash('a')), images.picture(hash('a')), images.picture(hash('a'))]).toEqual([null, null, null]);
  expect(asked.map(image => image.address)).toEqual([`/assets/${hash('a')}`]);
  asked[0].onload();
  expect(images.picture(hash('a'))).toBe(asked[0]);
  expect(woken).toBe(1);
  // One that cannot be had is not asked for again and again.
  images.picture(hash('b'));
  asked[1].onerror();
  expect([images.picture(hash('b')), images.picture(hash('b')), asked.length, woken]).toEqual([false, false, 2, 2]);
});

test('a picture is drawn whole in its own shape, or fills its room', () => {
  const calls = [];
  const ctx = new Proxy({}, { get: (_, name) => (...given) => calls.push([name, ...given]), set: () => true });
  const image = images.picture(hash('a'));
  Object.assign(image, { naturalWidth: 200, naturalHeight: 100 });
  const drawn = fit => {
    calls.length = 0;
    DRAW.image(ctx, { asset: hash('a'), rect: [0, 0, 100, 100], r: 10, fit });
    return calls.find(([name]) => name === 'drawImage').slice(2);
  };
  expect(drawn('contain')).toEqual([0, 25, 100, 50]);
  expect(drawn('cover')).toEqual([-50, 0, 200, 100]);
  // Until it has come, and if it never does, its room is kept and nothing is drawn into it.
  for (const letter of ['b', 'c']) {
    calls.length = 0;
    DRAW.image(ctx, { asset: hash(letter), rect: [0, 0, 100, 100], r: 10, fit: 'contain' });
    expect(calls.map(([name]) => name)).toContain('fill');
    expect(calls.map(([name]) => name)).not.toContain('drawImage');
  }
});

test('a picture that moves or changes its size stays the same picture on the way', () => {
  const node = rect => ({ key: 'a', thing: 'a', at: [0, 0], area: rect, shapes: [{ shape: 'image', asset: hash('a'), rect, r: 10, fit: 'contain' }] });
  const view = new View('s');
  view.update({ nodes: [node([0, 0, 100, 50])], bounds: [0, 0, 100, 50] }, 0);
  view.update({ nodes: [node([0, 0, 200, 100])], bounds: [0, 0, 200, 100] }, 1000);
  Object.assign(view.actors.get('a'), { start: 1000, length: 1000 });
  const { shapes } = view.actors.get('a').pose(1200);
  expect(shapes.length).toBe(1);
  expect(shapes[0].shape.rect[2]).toBeGreaterThan(100);
  expect(shapes[0].shape.rect[2]).toBeLessThan(200);
});

test('the pictures a scene shows can be listed, each once', () => {
  const shape = letter => ({ shape: 'image', asset: hash(letter) });
  const nodes = [{ shapes: [{ shape: 'rect' }, shape('a')] }, { shapes: [shape('b')] }, { shapes: [shape('a')] }];
  expect(images.shownIn(nodes)).toEqual([hash('a'), hash('b')]);
});

test('dropped pictures go side by side from where they were dropped', () => {
  const pictures = [{ asset: hash('a'), size: [360, 200], title: 'Budget' }, { asset: hash('b'), size: [100, 270], title: '' }];
  expect(images.placing(pictures, { surface: 's', at: [10.4, 20] })).toEqual([
    { kind: 'image', image: hash('a'), title: 'Budget', at: [10, 20], surface: 's' },
    { kind: 'image', image: hash('b'), at: [284, 20], surface: 's' },
  ]);
  // A pasted one has no place, so the surface finds room for it.
  expect(images.placing(pictures.slice(1), { surface: 's' })).toEqual([{ kind: 'image', image: hash('b'), surface: 's' }]);
  // On an empty canvas there is nothing to put it on yet.
  expect(images.placing(pictures.slice(1), undefined)).toEqual([
    { op: 'open', surface: 'pictures', module: 'board', title: 'Pictures' },
    { kind: 'image', image: hash('b') },
  ]);
});

test('a file name becomes a title only if it says something', () => {
  expect(images.titleOf('budget-chart_final.png')).toBe('budget chart final');
  for (const name of ['IMG_2034.jpeg', 'image.png', 'Screenshot 2031-01-02 at 10.00.00.png', 'a1.gif', '20310102_101500.jpg', '']) expect(images.titleOf(name)).toBe('');
});
