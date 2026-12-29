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
    { op: 'open', surface: expect.stringMatching(/^pictures-[a-z0-9]{6}$/), module: 'board', title: 'Pictures' },
    { kind: 'image', image: hash('b') },
  ]);
  // A board that was closed or undone cannot be opened again, so each time it is another.
  expect(images.placing(pictures, undefined)[0].surface).not.toBe(images.placing(pictures, undefined)[0].surface);
  // A title is as wide as it needs, also under a small picture.
  const small = [{ asset: hash('a'), size: [24, 24], title: 'Budget' }, { asset: hash('b'), size: [24, 24], title: 'Form' }];
  expect(images.placing(small, { surface: 's', at: [0, 0] })[1].at).toEqual([204, 0]);
});

test('pasted words stay words, and a pasted picture is taken and placed', async () => {
  const heard = {};
  const sent = [];
  globalThis.addEventListener = (name, listener) => { heard[name] = listener; };
  globalThis.fetch = async (address, { body }) => {
    sent.push(address);
    if (address === '/assets') return { ok: true, status: 200, json: async () => ({ asset: hash('d'), size: [100, 50] }) };
    return { ok: false, status: 422, text: async () => typeof body === 'string' && 'Edit 1 is wrong: the surface `s` is full' };
  };
  const notices = [];
  images.start({ front: () => 's', notice: words => notices.push(words), woke() {} });
  const paste = text => {
    const event = { prevented: false, preventDefault() { this.prevented = true; }, clipboardData: { files: [{ type: 'image/png', name: 'image.png' }], getData: () => text } };
    heard.paste(event);
    return event.prevented;
  };
  // A spreadsheet gives its cells as words and as a picture of them.
  expect([paste('Budget\t12'), sent.length]).toEqual([false, 0]);
  // The file of this picture was missing, and comes back with the paste.
  images.picture(hash('d'));
  asked.at(-1).onerror();
  expect(images.picture(hash('d'))).toBe(false);
  expect(paste('')).toBe(true);
  await new Promise(done => setTimeout(done, 5));
  expect(sent).toEqual(['/assets', '/edit']);
  expect(images.picture(hash('d'))).toBe(null);
  // Why it could not be placed is said as it is, not as if the canvas held no pictures.
  expect(notices).toEqual(['The canvas could not place the picture. Edit 1 is wrong: the surface `s` is full']);
});

test('pictures pasted one after the other on an empty canvas share one board', async () => {
  const heard = {};
  const edits = [];
  const before = [globalThis.addEventListener, globalThis.fetch];
  globalThis.addEventListener = (name, listener) => { heard[name] = listener; };
  let done;
  const both = new Promise(say => { done = say; });
  globalThis.fetch = async (address, { body }) => {
    await null;
    if (address === '/assets') return { ok: true, status: 200, json: async () => ({ asset: hash('e'), size: [100, 50] }) };
    if (edits.push(JSON.parse(body)) === 2) done();
    return { ok: true, status: 200 };
  };
  images.start({ front: () => undefined, notice() {}, woke() {} });
  const paste = () => heard.paste({ preventDefault() {}, clipboardData: { files: [{ type: 'image/png', name: 'image.png' }], getData: () => '' } });
  paste();
  paste();
  await both;
  [globalThis.addEventListener, globalThis.fetch] = before;
  expect(edits[0][0].op).toBe('open');
  expect(edits[1]).toEqual([{ kind: 'image', image: hash('e'), surface: edits[0][0].surface }]);
  // The window shows the board now.
  images.saw([edits[0][0].surface]);
});

test('a board for pictures is the only one, also when one could not be opened or is not shown yet', async () => {
  const heard = {};
  const edits = [];
  const before = [globalThis.addEventListener, globalThis.fetch];
  globalThis.addEventListener = (name, listener) => { heard[name] = listener; };
  let fails = 0;
  globalThis.fetch = async (address, { body }) => {
    await null;
    if (address === '/assets') return { ok: true, status: 200, json: async () => ({ asset: hash('f'), size: [100, 50] }) };
    edits.push(JSON.parse(body));
    return fails-- > 0 ? { ok: false, status: 500 } : { ok: true, status: 200 };
  };
  images.start({ front: () => undefined, notice() {}, woke() {} });
  const paste = () => heard.paste({ preventDefault() {}, clipboardData: { files: [{ type: 'image/png', name: 'image.png' }], getData: () => '' } });
  const settle = () => new Promise(done => setTimeout(done, 5));
  const opened = () => edits.filter(edit => edit[0].op === 'open').map(edit => edit[0].surface);
  // The first board does not come. Of the two that waited for it, one opens the next and the other goes on it.
  fails = 1;
  paste();
  paste();
  paste();
  await settle();
  expect(opened().length).toBe(2);
  expect(edits[2]).toEqual([{ kind: 'image', image: hash('f'), surface: opened()[1] }]);
  // The answer has come, the board is not shown yet: the next picture goes on it all the same.
  paste();
  await settle();
  expect(edits[3]).toEqual([{ kind: 'image', image: hash('f'), surface: opened()[1] }]);
  // Once the window shows it and it is closed again, pictures get a new board.
  images.saw(opened());
  paste();
  await settle();
  expect(opened().length).toBe(3);
  images.saw(opened());
  [globalThis.addEventListener, globalThis.fetch] = before;
});

test('a file name becomes a title only if it says something', () => {
  // A title is cut between letters, never inside one that takes two units.
  expect(images.titleOf(`${'a'.repeat(59)}\u{1F600}b.png`)).toBe(`${'a'.repeat(59)}\u{1F600}`);
  expect(images.titleOf('budget-chart_final.png')).toBe('budget chart final');
  expect(images.titleOf('Übersicht-Größen.png')).toBe('Übersicht Größen');
  for (const name of ['IMG_2034.jpeg', 'image.png', 'Screenshot 2031-01-02 at 10.00.00.png', 'a1.gif', '20310102_101500.jpg', '']) expect(images.titleOf(name)).toBe('');
});
