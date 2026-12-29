// Run with `bun test web`.
import { expect, test } from 'bun:test';

// What the modules use of a browser.
globalThis.matchMedia = () => ({ matches: true });
globalThis.document = { documentElement: { style: { setProperty() {} }, dataset: {} } };
const { setTheme } = await import('./palette.js');
const { SIZES, asTurned, extent, layout, pending, picked, pictures, render, room } = await import('./export.js');
setTheme('dark');

const words = (text, more = {}) => ({ shape: 'text', at: [-60, -10], lines: [text], size: 16, leading: 1.3, weight: 500, font: 'body', fill: 'ink', align: 'left', ...more });
const card = (id, x, y, title = id) => ({
  key: id, thing: id, at: [x, y], area: [-80, -30, 160, 60], drag: true, enter: 'pop',
  shapes: [{ shape: 'rect', rect: [-80, -30, 160, 60], r: 12, fill: 'panel', width: 0, lift: true }, words(title)],
});
const link = { key: 'a>b', thing: 'a>b', at: [300, 100], area: [-10, -10, 20, 20], enter: 'draw', shapes: [{ shape: 'curve', points: [[-120, 0], [-40, -80], [40, -80], [120, 0]], stroke: 'ink/60', width: 2, dashed: true, heads: [false, true] }] };
const board = { bounds: [100, 50, 400, 100], dots: true, nodes: [card('a', 180, 100, 'Form'), link, card('b', 420, 100, 'Confirm')] };
const plain = { fonts: false };
const svg = async (scene, options) => (await render(scene, { format: 'svg', ...plain, ...options })).text();

/** A canvas that remembers what was asked of it. */
function fake() {
  const calls = [];
  const ctx = new Proxy({}, { get: (_, name) => (name === 'measureText' ? () => ({ width: 0 }) : (...at) => { calls.push([name, ...at]); }), set: () => true });
  const made = [];
  const canvas = (width, height) => { made.push([width, height]); return { getContext: () => ctx, toBlob: (done, kind) => done(new Blob(['picture'], { type: kind })) }; };
  return { calls, canvas, made };
}

test('the names of the sizes are pixels', () => {
  expect(SIZES).toEqual({ '1080p': [1920, 1080], '2k': [2560, 1440], '4k': [3840, 2160] });
});

test('what is shown sits in the middle, with the same margin on both sides', () => {
  // One drawing is wider than the picture and one is taller, so each margin is the one that is left over once.
  const tall = { ...board, bounds: [0, 0, 1, 1], nodes: [card('a', 180, 100), card('b', 180, 900)] };
  for (const [scene, [width, height]] of Object.values(SIZES).flatMap(size => [[board, size], [tall, size]])) {
    const { crop: [x, y, w, h], scale, origin, padding } = layout(scene, { width, height });
    const [left, top] = [origin[0] + x * scale, origin[1] + y * scale];
    const [right, bottom] = [width - left - w * scale, height - top - h * scale];
    expect(left).toBeCloseTo(right, 6);
    expect(top).toBeCloseTo(bottom, 6);
    expect(Math.min(left, top)).toBeGreaterThanOrEqual(padding - 1e-6);
    // It is as large as the margins allow: one pair of them is exactly the padding.
    expect(Math.min(left, top)).toBeCloseTo(padding, 6);
  }
});

test('a picture is of the surface, wherever the drawing lies on it', async () => {
  const moved = { ...board, bounds: [9100, -4950, 400, 100], nodes: board.nodes.map(node => ({ ...node, at: [node.at[0] + 9000, node.at[1] - 5000] })) };
  const [here, there] = [layout(board, { width: 800, height: 600 }), layout(moved, { width: 800, height: 600 })];
  expect(there.scale).toBeCloseTo(here.scale, 6);
  expect(there.origin[0] + 9000 * there.scale).toBeCloseTo(here.origin[0], 4);
  expect(there.origin[1] - 5000 * there.scale).toBeCloseTo(here.origin[1], 4);
});

test('a link counts with all that is drawn of it, not with the area that reacts', () => {
  const [left, top, right, bottom] = extent(link);
  expect(left).toBeLessThan(180);
  expect(right).toBeGreaterThan(420);
  expect(top).toBeLessThanOrEqual(20);
  expect(bottom).toBeGreaterThanOrEqual(100);
  expect(extent({ at: [0, 0], shapes: [] })).toBeNull();
});

test('a drawing without a size is as large as it is, and the margin is around it', async () => {
  const text = await svg(board, { padding: 10 });
  const [, width, height] = /<svg[^>]* width="([\d.]+)" height="([\d.]+)"/.exec(text);
  const plan = layout(board, { padding: 10 });
  expect(plan.scale).toBe(1);
  expect([+width, +height]).toEqual([plan.width, plan.height]);
  expect(plan.width).toBeGreaterThanOrEqual(400 + 20);
});

test('only the things that are asked for are in the picture, and it is as large as they are', async () => {
  const text = await svg(board, { keys: ['b'] });
  expect(text).toContain('>Confirm</text>');
  expect(text).not.toContain('>Form</text>');
  expect(text).not.toContain('stroke-dasharray');
  const { crop } = layout(board, { keys: new Set(['b']) });
  expect(crop).toEqual([340, 70, 160, 60]);
});

test('a crop is the whole picture and nothing outside of it shows', async () => {
  const text = await svg(board, { crop: [100, 50, 200, 100], width: 400 });
  expect(text).toMatch(/<svg[^>]* width="400" height="200"/);
  expect(text).toContain('<clipPath id="crop"><rect x="0" y="0" width="400" height="200"/></clipPath>');
  expect(text).toContain('<g clip-path="url(#crop)">');
});

test('a small picture for a preview has exactly the size that is asked for', async () => {
  const text = await svg(board, { width: 160, height: 100 });
  expect(text).toMatch(/<svg[^>]* width="160" height="100" viewBox="0 0 160 100"/);
  const { scale, padding } = layout(board, { width: 160, height: 100 });
  expect(scale).toBeLessThan(0.4);
  expect(padding).toBeLessThan(10);
});

test('a picture of pixels is painted on a canvas of its own, in the size that is asked for', async () => {
  const { calls, canvas, made } = fake();
  const blob = await render(board, { width: 1920, height: 1080, canvas });
  expect(blob.type).toBe('image/png');
  expect(made).toEqual([[1920, 1080]]);
  expect(calls.find(([name]) => name === 'fillRect')).toEqual(['fillRect', 0, 0, 1920, 1080]);
  const { origin, scale } = layout(board, { width: 1920, height: 1080 });
  expect(calls.filter(([name]) => name === 'translate').slice(0, 2)).toEqual([['translate', ...origin], ['translate', 180, 100]]);
  expect(calls.find(([name]) => name === 'scale')).toEqual(['scale', scale, scale]);
  // Every card, the link with its head, and both titles.
  expect(calls.filter(([name]) => name === 'roundRect')).toHaveLength(2);
  expect(calls.filter(([name]) => name === 'fillText').map(([, text]) => text)).toEqual(['Form', 'Confirm']);
  expect(calls.filter(([name]) => name === 'bezierCurveTo')).toHaveLength(1);
});

test('without a background nothing is painted behind the drawing', async () => {
  const { calls, canvas } = fake();
  await render(board, { width: 320, height: 200, background: null, canvas });
  expect(calls.some(([name]) => name === 'fillRect')).toBe(false);
  expect(await svg(board, { background: null })).not.toContain('width="100%"');
  expect(await svg(board, { background: '#102030' })).toContain('<rect width="100%" height="100%" fill="#102030"/>');
});

/** Whether every element that opens is closed, in the right order. */
function balanced(text) {
  const open = [];
  for (const [, slash, name, self] of text.matchAll(/<(\/?)([a-zA-Z][\w:-]*)(?:\s[^<>]*?)?(\/?)>/g)) {
    if (self || name === 'meta' || name === 'link') continue;
    if (!slash) open.push(name);
    else if (open.pop() !== name) return false;
  }
  return open.length === 0;
}

test('every shape of a flat drawing becomes a shape of the SVG', async () => {
  const chart = {
    bounds: [0, 0, 300, 200], dots: false,
    nodes: [{
      key: 'all', at: [150, 100], area: [-100, -100, 200, 200], enter: 'fade',
      shapes: [
        { shape: 'arc', inner: 40, outer: 90, from: 0, sweep: Math.PI, fill: 'rose' },
        { shape: 'arc', inner: 40, outer: 90, from: 0, sweep: 2 * Math.PI, fill: 'sky/50' },
        { shape: 'area', points: [[-90, 0], [-30, -60], [30, -60], [90, 0]], base: 80, fill: 'teal' },
        { shape: 'blob', outlines: [[[0, 0], [10, 0], [10, 10], [0, 10]]], fill: 'amber' },
        { shape: 'rect', rect: [-20, -20, 40, 40], r: 0, stroke: 'ink', width: 3, lift: false },
        words('5 < 6 & "so on"', { align: 'center', halo: 'canvas', font: 'hand' }),
      ],
    }, link],
  };
  const text = await svg(chart, { title: 'Budget' });
  expect(balanced(text)).toBe(true);
  expect(text.startsWith('<svg xmlns="http://www.w3.org/2000/svg"')).toBe(true);
  // A half ring is two quarters outside and two inside, a whole one is four and four.
  expect(text.match(/<path d="M[^"]*"/g).filter(d => d.includes('A90 90')).map(d => d.match(/A/g).length)).toEqual([4, 4, 8, 8]);
  expect(text).toContain('<linearGradient id="fade');
  expect(text).toContain('fill-rule="evenodd"');
  expect(text).toContain('fill="#79bcff" fill-opacity="0.5"');
  expect(text).toContain('stroke-dasharray="6 6.4"');
  expect(text).toContain('5 &lt; 6 &amp; &quot;so on&quot;</text>');
  expect(text).toContain('text-anchor="middle"');
  expect(text).toContain('font-family="&quot;Patrick Hand&quot;, cursive"');
  // The halo is the same words with a wide line, under the words themselves.
  expect(text.match(/so on&quot;<\/text>/g)).toHaveLength(2);
  expect(text).toContain('>Budget</text>');
  expect(text).not.toContain('NaN');
  expect(text).not.toContain('undefined');
});

test('a card that is lifted keeps its shadow, and all cards share one', async () => {
  const text = await svg(board);
  expect(text.match(/<filter /g)).toHaveLength(1);
  expect(text).toContain('<feDropShadow dx="0" dy="9" stdDeviation="13" flood-color="#080410" flood-opacity="0.28"/>');
  expect(text.match(/filter="url\(#lift1\)"/g)).toHaveLength(2);
  expect(text).toContain('<pattern id="dots"');
});

test('a page is the drawing and its fonts and nothing that runs', async () => {
  const fonts = { Figtree: 'data:font/ttf;base64,RklH', Newsreader: 'data:font/ttf;base64,TkVXUw==', 'Patrick Hand': 'data:font/ttf;base64,SEFORA==' };
  const blob = await render(board, { format: 'html', title: 'Sign-up <now>', fonts });
  expect(blob.type).toStartWith('text/html');
  const text = await blob.text();
  expect(text.startsWith('<!doctype html>')).toBe(true);
  expect(balanced(text.slice(text.indexOf('<html')))).toBe(true);
  expect(text).toContain('<title>Sign-up &lt;now&gt;</title>');
  expect(text).toContain('<h1>Sign-up &lt;now&gt;</h1>');
  expect(text).toContain('@font-face{font-family:"Figtree";src:url("data:font/ttf;base64,RklH")');
  expect(text).toContain('@font-face{font-family:"Newsreader";src:url("data:font/ttf;base64,TkVXUw==")');
  // Only the fonts that are used are carried along.
  expect(text).not.toContain('Patrick Hand');
  expect(text).toContain('>Form</text>');
  expect(text).toContain('>Confirm</text>');
  for (const none of ['<script', 'javascript:', 'ws://', 'stylesheet', 'src="http', 'href="http', 'url("http', 'src="/', 'href="/', 'url("/', ' on']) {
    if (none === ' on') expect(text).not.toMatch(/\son[a-z]+=/);
    else expect(text).not.toContain(none);
  }
});

test('a format that does not exist is refused', async () => {
  await expect(render(board, { format: 'pdf' })).rejects.toThrow('There is no export as pdf.');
});

test('the line of a series is a part of it, although nobody can point at the line', async () => {
  const dot = { key: 'sales 0', thing: 'sales', at: [10, 10], area: [-4, -4, 8, 8], enter: 'draw', shapes: [{ shape: 'rect', rect: [-4, -4, 8, 8], radius: 4, fill: 'sky' }] };
  const line = what => ({ key: ` line ${what}`, at: [0, 0], area: [0, 0, 100, 50], enter: 'draw', shapes: [{ shape: 'curve', points: [[0, 0], [30, 40], [60, 40], [100, 0]], stroke: 'sky', width: 3.5, dashed: what === 'costs', heads: [false, false] }] });
  const chart = { bounds: [0, 0, 100, 50], dots: false, nodes: [line('sales'), line('costs'), dot] };
  expect(layout(chart, { keys: ['sales'] }).nodes.map(node => node.key)).toEqual([' line sales', 'sales 0']);
  expect(await svg(chart, { keys: ['sales'] })).not.toContain('stroke-dasharray');
  // The label of an axis has such a key as well, and is nobody's part.
  const label = { key: ' label sales', at: [0, 60], area: [0, 0, 40, 16], enter: 'fade', shapes: [words('sales')] };
  expect(layout({ ...chart, nodes: [...chart.nodes, label] }, { keys: ['sales'] }).nodes.map(node => node.key)).toEqual([' line sales', 'sales 0']);
  await expect(render({ ...chart, nodes: [label] }, { keys: ['sales'], ...plain, format: 'svg' })).rejects.toThrow('None of the things');
});

test('asking for things of which none is there is a mistake, not an empty picture', async () => {
  await expect(render(board, { keys: ['gone'], ...plain, format: 'svg' })).rejects.toThrow('None of the things');
  await expect(render(board, { keys: [] })).rejects.toThrow('None of the things');
});

test('a size that is not one is refused before anything is drawn', async () => {
  for (const wrong of [{ width: -1, height: 100 }, { width: 0 }, { height: NaN }, { limit: 0 }, { padding: -3 }, { crop: [0, 0, 10] }, { crop: [0, 0, -45, 10] }, { crop: [0, 0, 0, 20] }]) {
    await expect(render(board, { format: 'svg', ...plain, ...wrong })).rejects.toThrow();
  }
  await expect(render({ ...board, space: { spots: [] } }, { crop: [0, 0, 10, 10] })).rejects.toThrow('no flat surface');
});

test('a frame smaller than a unit keeps its shape, and a small picture keeps its limit', () => {
  const { width, height } = layout(board, { crop: [100, 50, 0.25, 0.5], width: 200 });
  expect([width, height]).toEqual([200, 400]);
  expect(layout(board, { width: 40, height: 40, padding: 24, limit: 0.01 }).scale).toBe(0.01);
});

test('what lies outside of a frame is not in the file', async () => {
  const text = await svg(board, { crop: [100, 50, 200, 100] });
  expect(text).toContain('>Form</text>');
  expect(text).not.toContain('Confirm');
  // A lifted card just above a frame still throws its shadow into it.
  const lifted = { bounds: [0, 0, 0, 0], dots: false, nodes: [card('a', 80, 30)] };
  expect(layout(lifted, { crop: [0, 61, 160, 20] }).nodes.length).toBe(1);
  expect(layout(lifted, { crop: [0, 100, 160, 20] }).nodes.length).toBe(0);
});

test('a title has room in a narrow drawing, and is smaller in a narrow picture', async () => {
  const title = 'Planning and priorities for February', measure = (words, font) => words.length * parseFloat(/([\d.]+)px/.exec(font)[1]) * 0.5;
  const small = { bounds: [0, 0, 0, 0], dots: false, nodes: [card('a', 80, 30, 'Form')] };
  const free = layout(small, { title }, measure);
  expect(free.width).toBe(Math.ceil(title.length * 13.5 + 2 * free.side));
  // The title of a picture with a size grows with it, so only a very long one has to give way.
  const long = title.repeat(4), fixed = layout(small, { title: long, width: 300 }, measure);
  expect(fixed.width).toBe(300);
  expect(long.length * fixed.letters * 0.5 + 2 * fixed.side).toBeCloseTo(300);
  expect(layout(small, { title: 'Plan', width: 300 }, measure).letters).toBeCloseTo((27 * 300) / 1440);
});

test('signs that XML cannot hold are left out of the words', async () => {
  const text = await svg({ bounds: [0, 0, 0, 0], dots: false, nodes: [card('a', 80, 30, '\u001b[31mred\u0000 & blue')] });
  expect(text).toContain('>[31mred &amp; blue</text>');
});

/** Stands in for the canvas that keeps pictures: `there` maps a hash to its bytes, and `gone` are hashes it lost. */
function assets(there, gone = []) {
  const old = [globalThis.Image, globalThis.fetch], asked = [];
  // A picture comes at once, or fails at once.
  globalThis.Image = class {
    naturalWidth = 200;
    naturalHeight = 100;
    set src(address) {
      this.address = address;
      queueMicrotask(() => (gone.some(hash => address.endsWith(hash)) ? this.onerror() : this.onload()));
    }
    addEventListener(name, heard) { const before = this[`on${name}`]; this[`on${name}`] = () => { before?.(); heard(); }; }
  };
  globalThis.fetch = async address => {
    asked.push(String(address));
    const hash = String(address).split('/').pop();
    return hash in there ? new Response(there[hash], { headers: { 'content-type': 'image/png' } }) : new Response('', { status: 404 });
  };
  return { asked, done: () => { [globalThis.Image, globalThis.fetch] = old; } };
}

const photo = (id, asset, x, y) => ({ key: id, thing: id, at: [x, y], area: [-100, -50, 200, 100], drag: true, enter: 'pop', shapes: [{ shape: 'image', asset, rect: [-100, -50, 200, 100], r: 10, fit: 'contain' }] });

test('a picture on a board is in every export: painted into the pixels, and with its bytes in an SVG and a page', async () => {
  const hash = '1'.repeat(64), stand = assets({ [hash]: 'bytes of a picture' });
  const scene = { bounds: [0, 0, 1, 1], dots: false, nodes: [card('a', 0, 0, 'Form'), photo('p', hash, 400, 0)] };
  try {
    // It counts for the size of the drawing like a card does.
    expect(extent(scene.nodes[1])).toEqual([300, -50, 500, 50]);
    // Pixels: the painter draws it, and the export waits until it has come instead of painting the place kept for it.
    const { calls, canvas } = fake();
    await render(scene, { canvas, background: null });
    const drawn = calls.filter(([name]) => name === 'drawImage');
    expect(drawn).toHaveLength(1);
    expect(drawn[0].slice(2)).toEqual([-100, -50, 200, 100]);
    // Shapes: the bytes are in the file, cut to the rounded corners, and nothing points back at the canvas.
    const address = `data:image/png;base64,${btoa('bytes of a picture')}`;
    const text = await svg(scene);
    expect(balanced(text)).toBe(true);
    expect(text).toContain(`<image x="-100" y="-50" width="200" height="100" preserveAspectRatio="none" href="${address}" clip-path="url(#clip`);
    expect(text).toMatch(/<clipPath id="clip\d+" ><path d="M-90 -50[^"]*"\/><\/clipPath>/);
    expect(text).not.toContain('/assets/');
    // What comes after the picture is not cut by its corners.
    const after = await svg({ ...scene, nodes: [photo('p', hash, 400, 0), card('a', 0, 0, 'Form')] });
    expect(after.match(/clip-path=/g)).toHaveLength(1);
    const html = await (await render(scene, { format: 'html', ...plain })).text();
    expect(html).toContain(`href="${address}"`);
    expect(html).not.toContain('/assets/');
    expect(html).not.toContain('<script');
  } finally {
    stand.done();
  }
});

test('a picture that the canvas has lost is a frame with a stroke through it, as on the page, and one without bytes is a mistake', async () => {
  const [lost, half] = ['2'.repeat(64), '3'.repeat(64)];
  // The first cannot be had at all. The second can be shown, and then its bytes cannot be read.
  const stand = assets({}, [lost]);
  try {
    const text = await svg({ bounds: [0, 0, 1, 1], dots: false, nodes: [photo('p', lost, 0, 0)] });
    expect(text).not.toContain('<image');
    expect(text).toContain('stroke-dasharray="6 6"');
    const { calls, canvas } = fake();
    await render({ bounds: [0, 0, 1, 1], dots: false, nodes: [photo('p', lost, 0, 0)] }, { canvas });
    expect(calls.map(([name]) => name)).not.toContain('drawImage');
    await expect(svg({ bounds: [0, 0, 1, 1], dots: false, nodes: [photo('q', half, 0, 0)] })).rejects.toThrow(`no picture ${half}`);
  } finally {
    stand.done();
  }
});

test('a scene in space is exported as the window has turned it, and a flat one as it is', () => {
  const scene = { nodes: [], space: { view: [0.6, 0.4], turn: true, spots: [] } };
  // What the person looks at: the way the view faces now, not the way the scene was set up.
  expect(asTurned(scene, { aim: { yaw: 2.5, pitch: 0.1, far: 9 } }).space).toEqual({ view: [2.5, 0.1], turn: true, spots: [] });
  expect(scene.space.view).toEqual([0.6, 0.4]);
  // Before a view has shown it there is nothing to follow.
  expect(asTurned(scene, undefined)).toBe(scene);
  expect(asTurned(scene, { aim: {} })).toBe(scene);
  // A flat surface stays whole and fitted, wherever the camera of the window is.
  expect(asTurned(board, { aim: { x: 900, y: 900, zoom: 4, yaw: 1, pitch: 1 } })).toBe(board);
});

test('the room of a scene in space is the room of the bodies that are in it', () => {
  const body = (key, center) => ({ key, thing: key, shapes: [{ shape: 'solid', center, size: [1, 2, 1] }] });
  const tube = { key: 't', thing: 't', shapes: [{ shape: 'tube', points: [[0, 0, 0], [4, 0, 0]], thick: 0.5 }] };
  expect(room({ nodes: [body('a', [0, 1, 0])], space: { spots: [] } })).toEqual({ low: [-0.5, 0, -0.5], high: [0.5, 2, 0.5] });
  expect(room({ nodes: [body('a', [0, 1, 0]), tube], space: { spots: [] } })).toEqual({ low: [-0.5, -0.25, -0.5], high: [4.25, 2, 0.5] });
  expect(room({ nodes: [], space: { spots: [] } })).toEqual({ low: [-1, -1, -1], high: [1, 1, 1] });
  // The head of an arrow is wider than its rod, and a tube swings out of the box around its points where it bends.
  const arrow = { key: 'r', thing: 'r', shapes: [{ shape: 'tube', points: [[0, 0, 0], [4, 0, 0]], thick: 1, heads: [false, true] }] };
  expect(room({ nodes: [arrow], space: { spots: [] } }).low[1]).toBe(-1.9);
  const bent = { key: 'p', thing: 'p', shapes: [{ shape: 'tube', points: [[0, 0, 0], [10, -10, 0], [20, -9, 0], [30, 5, 0]], thick: 1, closed: false, heads: [false, false] }] };
  expect(room({ nodes: [bent], space: { spots: [] } }).low[1]).toBeLessThan(-10.5);
});

test('while the choice is open a number chooses, and so does what stands beside it', () => {
  const what = text => picked(text)?.what;
  expect(['1', '4', '5'].map(what)).toEqual(['export-1080p', 'export-html', 'export-svg']);
  // Dictated letter by letter, the label of a choice begins with the number of another one.
  expect(['4K ', '4k.', '2K', '1080p ', '4 K'].map(what)).toEqual(['export-4k', 'export-4k', 'export-2k', 'export-1080p', 'export-4k']);
  expect(['9', '42', '4x'].map(what)).toEqual([undefined, undefined, undefined]);
});

test('letters are held back for the choice only while they can still become one', () => {
  expect(['2', '2 ', '4K', '10', '1080', '1080p '].map(pending)).toEqual([true, true, true, true, true, true]);
  // "2 more cards" and "10 items" are words for the conversation, and so is everything that begins with a letter.
  expect(['2 m', '10 i', '4x', '7', 'h', 's', ''].map(pending)).toEqual([false, false, false, false, false, false, false]);
});

/** The page as far as the choice needs it: the field of the words, the things that lie over the canvas, and events. */
function page() {
  const heard = {}, layers = [], said = [];
  const element = () => ({ dataset: {}, classList: { add() {} }, append() {}, setAttribute() {}, addEventListener() {}, remove() { layers.splice(layers.indexOf(this), 1); } });
  const field = { id: 'words', value: '', dispatchEvent() {} };
  const old = { document: globalThis.document, addEventListener: globalThis.addEventListener, MutationObserver: globalThis.MutationObserver, requestAnimationFrame: globalThis.requestAnimationFrame };
  Object.assign(globalThis, {
    document: {
      ...old.document, visibilityState: 'visible', activeElement: field, head: { append() {} }, body: { append: made => layers.push(made) },
      createElement: element, getElementById: id => (id === 'words' ? field : null), querySelectorAll: () => layers.filter(layer => layer.dataset.layer),
    },
    addEventListener: (name, act) => { heard[name] = act; },
    MutationObserver: class { observe() {} disconnect() {} },
    requestAnimationFrame() {},
  });
  pictures.start({ notice: text => said.push(text) });
  /** Changes the field as a program or a person does, and waits until a choice would have been made. */
  const put = async (value, inputType, more = {}, meanwhile = () => {}) => {
    heard.beforeinput({ target: field });
    field.value = value;
    heard.input({ target: field, inputType, ...more });
    meanwhile();
    await new Promise(done => setTimeout(done, 200));
  };
  return { field, layers, said, put, element, open: () => { pictures.close(); pictures.choose(); }, done: () => { pictures.close(); Object.assign(globalThis, old); } };
}

test('words that arrive in one piece choose only when they are new, complete and nothing lies over the choice', async () => {
  const { field, layers, said, put, element, open, done } = page();
  try {
    // With nothing drawn yet, an export that was chosen says so: that is how a choice shows here.
    open();
    await put('4K ', 'insertText');
    expect([said.length, field.value]).toEqual([1, '']);
    // A correction that leaves a number is no choice, and the words stay.
    open();
    field.value = '29';
    await put('2', 'deleteContentBackward');
    expect([said.length, field.value]).toEqual([1, '2']);
    // Neither is a word that is still being composed.
    field.value = '';
    open();
    await put('3', 'insertCompositionText', { isComposing: true });
    expect([said.length, field.value]).toEqual([1, '3']);
    // What comes to lie over the choice before it is made keeps the words.
    field.value = '';
    open();
    await put('4K ', 'insertText', {}, () => layers.push(Object.assign(element(), { dataset: { layer: '30' } })));
    expect([said.length, field.value]).toEqual([1, '4K ']);
  } finally {
    done();
  }
});

test('the choice lies under the words, so that the dock beside them can still be pressed while its veil fills the window', () => {
  const { layers, open, done } = page();
  try {
    const under = [], find = document.getElementById;
    document.getElementById = id => (id === 'talk' ? { before: made => under.push(made) } : find(id));
    open();
    // It is put in front of the row of the words in the page, and not at the end, over everything.
    expect([under.length, layers.length]).toEqual([1, 0]);
    expect(under[0].dataset.layer).toBe(20);
  } finally {
    done();
  }
});
