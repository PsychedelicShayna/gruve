// Run with `bun test web`. The browser is stood in for: a painter that writes down what it was asked, a page of a few
// elements, and a server that answers an order by hand. The export of chosen things is the real one, because the frame
// view saves and copies through it.
import { beforeEach, expect, test } from 'bun:test';

function element(tag) {
  const listeners = {}, classes = new Set();
  const made = {
    tag, id: '', textContent: '', value: '', children: [], attributes: {}, dataset: {}, parent: null, style: {}, hidden: false,
    classList: { add: c => classes.add(c), toggle: (c, on) => (on ? classes.add(c) : classes.delete(c)), contains: c => classes.has(c) },
    setAttribute: (name, value) => { made.attributes[name] = value; if (name === 'data-layer') made.dataset.layer = String(value); },
    addEventListener: (name, act) => { listeners[name] = act; },
    dispatchEvent: () => { typed += 1; },
    tell: (name, event = {}) => listeners[name](event),
    append: (...more) => more.forEach(child => { child.parent = made; made.children.push(child); }),
    prepend: child => { child.parent = made; made.children.unshift(child); },
    remove: () => { made.parent.children = made.parent.children.filter(child => child !== made); },
    contains: () => false,
  };
  return made;
}
const talk = element('div'), words = element('input'), head = element('head'), body = element('body');
let pressed = [], others = [], typed = 0;
globalThis.matchMedia = () => ({ matches: true });
Object.assign(globalThis, {
  document: {
    documentElement: { style: { setProperty() {} }, dataset: {} },
    head, body,
    getElementById: id => ({ talk, words })[id],
    createElement: element,
    activeElement: words,
    querySelectorAll: () => [...body.children, ...talk.children, ...others].filter(child => child.dataset.layer),
  },
  addEventListener: (name, act, capture) => { if (name === 'keydown' && capture) pressed.push(act); },
  requestAnimationFrame: act => act(),
  Event: class { constructor(type) { this.type = type; } },
});

const { layout } = await import('./export.js');
const { selectionExport } = await import('./selection-export.js');
const { frame, frameAround, contentOf, describe, optionsFor, inside, keyAct, LAYER } = await import('./frame.js');

// Five cards in a row, a link from the first to the second that swings far below them, and a label under the third.
const box = (id, x, more = {}) => ({ key: id, thing: id, at: [x, 100], shapes: [{ shape: 'rect', rect: [-80, -30, 160, 60], width: 2, ...more }] });
const link = { key: 'l1', thing: 'l1', at: [0, 0], shapes: [{ shape: 'curve', points: [[100, 130], [250, 300], [400, 130]], width: 2, heads: [false, true] }] };
const label = { key: 'c~label', thing: 'c', at: [700, 100], shapes: [{ shape: 'text', at: [0, 40], lines: ['Budget'], size: 20, weight: 500, leading: 1.2, align: 'center' }] };
const scene = { dots: true, nodes: [box('a', 100), box('b', 400), link, box('c', 700), label, box('d', 1000), box('e', 1300)] };
const NAMES = { a: 'Form', b: 'Confirm', c: 'Budget', d: 'Pay', e: 'Done' };
const told = (rev = 4, doc = 'd1', drawn = scene) => ({
  type: 'stage', doc, rev, surfaces: [{ id: 's', title: 'Sign-up' }],
  shown: [{ id: 's', title: 'Sign-up', scene: drawn, names: NAMES, embeds: {} }],
});
const close = (a, b) => a.every((v, i) => Math.abs(v - b[i]) < 1e-6);
const measure = (text, font) => text.length * parseFloat(font.split(' ')[1]) * 0.5;

let log, refuse, pointed, stroke;
const blobs = [];
const settled = () => new Promise(done => setTimeout(done, 0));
const press = (key, more = {}) => {
  let passed = true;
  for (const act of pressed) act({ key, ...more, preventDefault() {}, stopImmediatePropagation() { passed = false; } });
  return passed;
};
const view = () => body.children.find(child => child.id === 'frame');
/** The server answers an order for the frame view with what comes along: here the link, when both of its ends are there. */
function answer(rev = 4) {
  const asked = log.findLast(([what, message]) => what === 'send' && message.to === 'frame')[1];
  const keys = [...asked.things, ...(asked.things.includes('a') && asked.things.includes('b') ? ['l1'] : [])];
  const order = { type: 'export', id: 9, doc: 'd1', rev, surface: asked.surface, things: asked.things, keys, to: 'frame' };
  selectionExport.hear(order);
}
const paints = () => log.filter(([what]) => what === 'paint').map(([, options]) => options);
const group = name => view().children[1].children.filter(child => child.attributes.role === 'group').find(row => row.attributes['aria-label'] === name);
const on = name => group(name).children.filter(button => button.classList.contains('on')).map(button => button.dataset.value);

selectionExport.start({
  send: message => { log.push(['send', message]); return true; },
  notice: text => log.push(['notice', text]),
  views: () => new Map([['s', { id: 's', names: NAMES, pointed, meaning: key => ({ id: key }), light() {} }]]),
  plan: layout,
  paint: async (drawn, options) => { log.push(['paint', options]); blobs.push({ type: 'image/png', options }); return blobs.at(-1); },
  copy: async made => { if (refuse) throw new Error('no'); log.push(['copy', made]); },
  save: (made, name) => log.push(['save', made, name]),
});
frame.start({
  send: message => { log.push(['send', message]); return true; },
  notice: text => log.push(['notice', text]),
  laser: { last: () => stroke, get strokes() { return stroke?.points ? [{ id: stroke.id, flat: true, points: stroke.points }] : []; } },
  paint: async (drawn, options) => { log.push(['paint', options]); blobs.push({ type: 'image/png', options }); return blobs.at(-1); },
  url: made => `blob:${blobs.indexOf(made)}`,
  forget: () => {},
});

beforeEach(() => {
  frame.close();
  selectionExport.settle('leave');
  [log, refuse, pointed, stroke, others, typed] = [[], false, new Set(), null, [], 0];
  words.value = '';
  document.activeElement = words;
  for (const one of [selectionExport, frame]) { one.hear(told(1, 'other')); one.hear(told()); }
});

test('a frame only grows: the same margin on every side, then room for the proportion, around the middle', () => {
  expect(frameAround([10, 20, 400, 100])).toEqual([10, 20, 400, 100]);
  // A tenth of the larger side on all four sides.
  expect(frameAround([10, 20, 400, 100], 0.1)).toEqual([-30, -20, 480, 180]);
  // Too wide for a square: it grows in height only, as much above as below.
  expect(frameAround([0, 0, 400, 100], 0, 1)).toEqual([0, -150, 400, 400]);
  // Too tall for 16 to 9: it grows in width only.
  expect(close(frameAround([0, 0, 90, 90], 0, 16 / 9), [-35, 0, 160, 90])).toBe(true);
  for (const ratio of [16 / 9, 4 / 3, 1, 3 / 4]) for (const content of [[5, 5, 300, 40], [5, 5, 40, 300], [0, 0, 120, 90]]) {
    const [x, y, w, h] = frameAround(content, 0.08, ratio), by = 0.08 * Math.max(content[2], content[3]);
    expect(Math.abs(w / h - ratio)).toBeLessThan(1e-9);
    // Nothing of the content or its margin is cut, and it stays in the middle.
    expect(x <= content[0] - by + 1e-9 && y <= content[1] - by + 1e-9 && w >= content[2] + 2 * by - 1e-9 && h >= content[3] + 2 * by - 1e-9).toBe(true);
    expect(close([x + w / 2, y + h / 2], [content[0] + content[2] / 2, content[1] + content[3] / 2])).toBe(true);
  }
});

test('the content is what the painter draws: the swing of a link, its head, a label and a shadow, not the boxes', () => {
  // Two cards alone: their boxes, with half of the stroke.
  expect(contentOf(scene, ['a', 'b'], measure)).toEqual([20, 70, 460, 60]);
  // With the link, which swings to 300 and has a head of 5 + 2 * 2.6 and half its width around every point.
  const [, y, , h] = contentOf(scene, ['a', 'b', 'l1'], measure);
  expect(y + h).toBeCloseTo(300 + 1 + 5 + 5.2);
  // The words under a card belong to it.
  expect(contentOf(scene, ['c'], measure)).toEqual([620, 70, 160, 94]);
  // What is lifted throws a shadow. It gets the same room on every side, so that the thing stays in the middle.
  const lifted = { nodes: [box('a', 100, { lift: true })] };
  expect(contentOf(lifted, ['a'], measure)).toEqual([20 - 35, 70 - 35, 160 + 70, 60 + 70]);
});

test('a loop holds the things whose middle is in it, whole, and a link only by its ends', () => {
  const around = (x, y, w, h) => ({ bounds: { x, y, w, h } });
  // The loop cuts through the fourth card, whose middle is outside: it is not in the picture at all.
  expect(inside(scene, around(0, 0, 950, 200), measure)).toEqual(['a', 'b', 'c']);
  // The middle of the link is in this loop, but it is a line: the server brings it when both of its ends are there.
  expect(inside(scene, around(150, 60, 500, 300), measure)).toEqual(['b']);
  expect(inside(scene, around(200, 180, 100, 150), measure)).toEqual(['l1']);
  // The line as it was drawn counts, not the rectangle around it: this one goes round the first and the third card.
  const bent = { bounds: { x: 0, y: 0, w: 800, h: 400 }, points: [[0, 0], [200, 0], [200, 300], [600, 300], [600, 0], [800, 0], [800, 400], [0, 400]] };
  expect(inside(scene, bent, measure)).toEqual(['a', 'c']);
  expect(inside(scene, around(2000, 2000, 50, 50), measure)).toEqual([]);
});

test('the picture that is painted has the size and the crop of its description', () => {
  for (const proportion of ['as-is', '16:9', '4:3', '1:1', '3:4']) for (const margin of ['tight', 'balanced', 'roomy']) {
    const description = describe(scene, { keys: ['a', 'b', 'l1'], proportion, margin }, measure);
    const plan = layout(scene, optionsFor(description), measure), [x, y, w, h] = description.crop;
    expect([plan.width, plan.height]).toEqual([description.width, description.height]);
    expect(plan.crop).toEqual(description.crop);
    // The frame fills the picture from corner to corner: no margin of the painter's own is added.
    expect(Math.abs(plan.origin[0] + x * plan.scale)).toBeLessThan(0.5);
    expect(Math.abs(plan.origin[1] + y * plan.scale)).toBeLessThan(0.5);
    expect(Math.abs(w * plan.scale - plan.width) + Math.abs(h * plan.scale - plan.height)).toBeLessThan(1);
    // Everything that was chosen is in it, whole.
    const [cx, cy, cw, ch] = contentOf(scene, ['a', 'b', 'l1'], measure);
    expect(x < cx && y < cy && x + w > cx + cw && y + h > cy + ch).toBe(true);
    expect(plan.nodes.map(node => node.key)).toEqual(['a', 'b', 'l1']);
  }
  // Two pixels a unit, and less when a side would be longer than 4096.
  expect(describe(scene, { keys: ['a'], proportion: '1:1', margin: 'tight' }, measure)).toMatchObject({ width: 339, height: 339, proportion: '1:1', margin: 'tight' });
  expect(describe({ nodes: [box('a', 0), box('z', 5000)] }, { proportion: '16:9' }, measure)).toMatchObject({ width: 4096, height: 2304 });
  // An area is exact: no margin, and no names, so that whatever lies in it is shown and cut where it ends.
  const area = describe(scene, { keys: ['a'], area: [300, 0, 300, 200], margin: 'roomy' }, measure);
  expect(area).toEqual({ crop: [300, 0, 300, 200], width: 600, height: 400, proportion: 'as-is', margin: 'roomy' });
  expect(layout(scene, optionsFor(area), measure).nodes.map(node => node.key)).toEqual(['b', 'l1']);
  // Words that are no choice are the usual ones.
  expect(describe(scene, { keys: ['a'], proportion: 'wide', margin: 'huge' }, measure)).toMatchObject({ proportion: 'as-is', margin: 'balanced' });
  expect(() => describe({ ...scene, space: {} }, {})).toThrow('space');
});

test('what is saved is the picture that is shown, made once from the description that the view names', async () => {
  expect(frame.things('s', ['a', 'b'])).toBe(true);
  expect(log.at(-1)).toEqual(['send', { type: 'export', surface: 's', things: ['a', 'b'], to: 'frame' }]);
  // The order for the frame view paints nothing by itself and saves nothing.
  answer();
  await settled();
  expect(Number(view().dataset.layer)).toBe(LAYER);
  expect(log.some(([what]) => what === 'save' || what === 'copy')).toBe(false);
  expect([on('Proportion'), on('Margin'), group('What the loop means').hidden]).toEqual([['as-is'], ['balanced'], true]);
  frame.choose('proportion', '16:9');
  frame.choose('margin', 'roomy');
  await settled();
  const { description, blob } = await frame.painted;
  expect(description).toEqual(describe(scene, { keys: ['a', 'b', 'l1'], proportion: '16:9', margin: 'roomy' }));
  // Every choice was painted once, and the last one is on the page with its size in words.
  expect(paints().length).toBe(3);
  expect(paints().at(-1)).toEqual({ keys: ['a', 'b', 'l1'], crop: description.crop, width: description.width, height: description.height, padding: 0 });
  const [image, panel] = [view().children[0].children[0], view().children[1]];
  expect(image.src).toBe(`blob:${blobs.indexOf(blob)}`);
  expect(panel.children[1].textContent).toBe(`2 things · ${description.width} by ${description.height} pixels`);
  expect(Math.abs(description.width / description.height - 16 / 9)).toBeLessThan(0.002);

  // Enter saves that very picture, under the name of the canvas, and nothing is painted again for it.
  expect(press('Enter')).toBe(false);
  await settled();
  expect(log.filter(([what]) => what === 'save')).toEqual([['save', blob, 'sign-up-2-things.png']]);
  expect(layout(scene, blob.options)).toMatchObject({ width: description.width, height: description.height, crop: description.crop });
  expect(paints().length).toBe(3);
  expect(log.at(-1)).toEqual(['notice', 'Saved sign-up-2-things.png']);
  expect(frame.open).toBe(false);
});

test('keys choose from the empty field of the words only, and Escape closes the view and nothing below it', async () => {
  const free = { free: true, loop: true };
  expect(['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'Tab', 'Enter', 'c', 'C', 'Escape', 'x'].map(key => keyAct({ key }, free)))
    .toEqual(['left', 'right', 'up', 'down', 'mode', 'save', 'copy', 'copy', 'close', null]);
  // Tab means something only when a loop can be read in two ways, and with Control a C is the browser's.
  expect([keyAct({ key: 'Tab' }, { free: true, loop: false }), keyAct({ key: 'c', ctrlKey: true }, free), keyAct({ key: 'Enter', repeat: true }, free)]).toEqual([null, null, null]);
  expect(['ArrowLeft', 'Enter', 'c', 'Escape'].map(key => keyAct({ key }, { free: false, loop: true }))).toEqual([null, null, null, 'close']);

  frame.whole();
  await settled();
  expect(view().children[1].children[1].textContent).toMatch(/^The whole surface · /);
  // Right and left go through the proportions and round, up and down through the margins and stop at the ends.
  expect(press('ArrowRight')).toBe(false);
  expect(frame.chosen).toEqual({ mode: 'things', proportion: '16:9', margin: 'balanced' });
  press('ArrowLeft'); press('ArrowLeft');
  expect(frame.chosen.proportion).toBe('3:4');
  press('ArrowUp'); press('ArrowUp');
  expect(frame.chosen.margin).toBe('roomy');
  press('ArrowDown'); press('ArrowDown'); press('ArrowDown');
  expect(frame.chosen.margin).toBe('tight');
  // No loop: Tab is not the view's.
  expect(press('Tab')).toBe(true);
  // With words in the field, the keys are for the words.
  words.value = 'make it';
  expect([press('ArrowRight'), press('Enter'), press('c')]).toEqual([true, true, true]);
  expect(frame.chosen.proportion).toBe('3:4');
  // Something that lies above gets Escape first.
  words.value = '';
  others = [{ dataset: { layer: '40' } }];
  expect(press('Escape')).toBe(true);
  expect(frame.open).toBe(true);
  others = [];
  expect(press('Escape')).toBe(false);
  expect(frame.open).toBe(false);
  expect(log.some(([what]) => what === 'save' || what === 'copy')).toBe(false);
});

test('a C copies after a moment, unless a letter follows it, which makes it the beginning of a word', async () => {
  frame.whole();
  await settled();
  expect(press('c')).toBe(false);
  // "can": the C goes to the words, the A goes on to them, and nothing is copied.
  expect(press('a')).toBe(true);
  expect([words.value, typed]).toEqual(['c', 1]);
  await new Promise(done => setTimeout(done, 220));
  expect(log.some(([what]) => what === 'copy')).toBe(false);
  expect(frame.open).toBe(true);
  words.value = '';
  press('C');
  await new Promise(done => setTimeout(done, 220));
  const { blob } = { blob: blobs.at(-1) };
  expect(log.filter(([what]) => what === 'copy')).toEqual([['copy', blob]]);
  expect(log.at(-1)).toEqual(['notice', 'Copied as a picture']);
  expect(frame.open).toBe(false);
});

test('a picture that the browser keeps from the clipboard waits in the line of the export', async () => {
  refuse = true;
  frame.whole();
  await settled();
  await frame.act('copy');
  expect(selectionExport.waiting).toBe(true);
  refuse = false;
  await selectionExport.settle('save');
  expect(log.filter(([what]) => what === 'save').map(([, , name]) => name)).toEqual(['sign-up-frame.png']);
});

test('a loop is offered both ways, the things in it first, and Tab makes it the area', async () => {
  stroke = { id: 'k1', surface: 's', closed: true, color: 'leaf', bounds: { x: 0, y: 20, w: 850, h: 160 } };
  expect(frame.items({ view: { id: 's', pointed, meaning: key => ({ id: key }) } })).toMatchObject({ head: '', items: [{ label: 'Frame what the laser circled' }] });
  expect(frame.auto()).toBe(true);
  expect(log.at(-1)).toEqual(['send', { type: 'export', surface: 's', things: ['a', 'b', 'c'], to: 'frame' }]);
  answer();
  await settled();
  expect([group('What the loop means').hidden, on('What the loop means'), group('Margin').hidden]).toEqual([false, ['things'], false]);
  // The three cards whole, with the link between two of them, although it swings out of the loop.
  let { description } = await frame.painted;
  expect(description.keys).toEqual(['a', 'b', 'c', 'l1']);
  expect(description.crop[1] + description.crop[3]).toBeGreaterThan(311);
  // Exactly the area: the rectangle around the loop, which cuts the link, and no margin to choose.
  expect(press('Tab')).toBe(false);
  ({ description } = await frame.painted);
  expect(description).toMatchObject({ crop: [0, 20, 850, 160], width: 1700, height: 320 });
  expect(description.keys).toBeUndefined();
  expect([on('What the loop means'), group('Margin').hidden]).toEqual([['area'], true]);
  press('ArrowUp');
  expect(frame.chosen.margin).toBe('balanced');
  // A proportion grows the area and cuts nothing of it.
  press('ArrowRight');
  ({ description } = await frame.painted);
  expect(close(description.crop, [0, 100 - 850 * 9 / 32, 850, 850 * 9 / 16])).toBe(true);
  await frame.act('save');
  expect(log.filter(([what]) => what === 'save').map(([, made, name]) => [made.options.crop, name])).toEqual([[description.crop, 'sign-up-area.png']]);
});

test('a stroke that is no loop is no crop: one line says so, and what is pointed at is framed', async () => {
  // An open stroke, and a point.
  for (const last of [{ id: 'k2', surface: 's', closed: false, bounds: { x: 0, y: 0, w: 900, h: 200 } }, { id: 'k3', surface: 's', closed: true, bounds: { x: 100, y: 100, w: 0, h: 0 } }]) {
    stroke = last;
    log = [];
    pointed = new Set(['d']);
    expect(frame.items({ view: { id: 's', pointed, meaning: key => ({ id: key }) }, node: { thing: 'd' } }).items.map(item => item.label)).toEqual(['Frame…']);
    expect(frame.circled()).toBe(true);
    expect(log).toEqual([['notice', 'The last laser stroke is not a closed loop, so it frames nothing.'], ['send', { type: 'export', surface: 's', things: ['d'], to: 'frame' }]]);
    // With nothing pointed at, the row of the settings frames the whole surface and says why.
    pointed = new Set();
    log = [];
    expect(frame.auto()).toBe(true);
    expect(log.map(([what]) => what)).toEqual(['paint', 'notice']);
    frame.close();
  }
  // A loop round nothing is its area, and says so.
  stroke = { id: 'k4', surface: 's', closed: true, bounds: { x: 180, y: 0, w: 140, h: 60 } };
  frame.circled();
  await settled();
  expect([frame.chosen.mode, group('What the loop means').hidden, view().children[1].children[3].textContent]).toEqual(['area', true, 'Nothing has its middle inside the loop, so this is its area.']);
});

test('the view follows the canvas it frames, and goes with it', async () => {
  frame.things('s', ['a', 'b']);
  // The order can be ahead of the telling of the canvas that it is about: it waits for that one.
  answer(5);
  expect(frame.open).toBe(false);
  const moved = { ...scene, nodes: scene.nodes.map(node => (node.key === 'b' ? box('b', 400, { rect: [-80, -30, 160, 200] }) : node)) };
  for (const one of [selectionExport, frame]) one.hear(told(5, 'd1', moved));
  await settled();
  expect(frame.open).toBe(true);
  frame.choose('proportion', '1:1');
  // The canvas changes under the view: the choice stays, and the server is asked again what belongs to the things.
  log = [];
  for (const one of [selectionExport, frame]) one.hear(told(6));
  expect(log.find(([what]) => what === 'send')).toEqual(['send', { type: 'export', surface: 's', things: ['a', 'b'], to: 'frame' }]);
  answer(6);
  await settled();
  expect(frame.chosen.proportion).toBe('1:1');
  expect((await frame.painted).description).toEqual(describe(scene, { keys: ['a', 'b', 'l1'], proportion: '1:1' }));
  // What was framed is taken away, or another canvas is opened: the view goes.
  for (const one of [selectionExport, frame]) one.hear(told(7, 'd1', { nodes: [box('e', 1300)] }));
  expect([frame.open, log.at(-1)]).toEqual([false, ['notice', 'What was framed is gone.']]);
  frame.whole();
  for (const one of [selectionExport, frame]) one.hear(told(1, 'd2'));
  expect(frame.open).toBe(false);
});

test('a picture that the assistant asks for in a proportion is made from the same description', async () => {
  const order = { type: 'export', id: 7, doc: 'd1', rev: 4, surface: 's', things: ['a', 'b'], keys: ['a', 'b', 'l1'], to: 'file', frame: { proportion: '1:1', margin: 'tight' } };
  await selectionExport.hear(order);
  const description = describe(scene, { keys: ['a', 'b', 'l1'], proportion: '1:1', margin: 'tight' });
  expect(paints()).toEqual([optionsFor(description)]);
  expect(description.width).toBe(description.height);
  expect(log.at(-1)).toEqual(['send', { type: 'exported', id: 7, doc: 'd1', rev: 4, ok: true, text: `Saved sign-up-2-things.png to the person's downloads: 2 things, ${description.width} by ${description.height} pixels.` }]);
  // Without a frame it is the picture it always was.
  log = [];
  await selectionExport.hear({ ...order, frame: undefined });
  expect(paints()[0].crop).toBeUndefined();
});
