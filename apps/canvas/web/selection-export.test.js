// Run with `bun test web`. The browser is stood in for: a painter that writes down what it was asked, a clipboard that
// can refuse, and a page that is only a few elements.
import { beforeEach, expect, test } from 'bun:test';

function element(tag) {
  const listeners = {}, classes = new Set();
  const made = {
    tag, id: '', textContent: '', value: '', children: [], attributes: {}, dataset: {}, parent: null, style: {},
    classList: { add: c => classes.add(c) },
    setAttribute: (name, value) => { made.attributes[name] = value; if (name === 'data-layer') made.dataset.layer = String(value); },
    addEventListener: (name, act) => { listeners[name] = act; },
    tell: (name, event = {}) => listeners[name](event),
    append: (...more) => more.forEach(child => { child.parent = made; made.children.push(child); }),
    prepend: child => { child.parent = made; made.children.unshift(child); },
    remove: () => { made.parent.children = made.parent.children.filter(child => child !== made); },
    contains: () => false,
  };
  return made;
}
const talk = element('div'), words = element('input'), head = element('head');
let pressed = null, others = [];
globalThis.matchMedia = () => ({ matches: true });
Object.assign(globalThis, {
  document: {
    documentElement: { style: { setProperty() {} }, dataset: {} },
    head,
    getElementById: id => ({ talk, words })[id],
    createElement: element,
    activeElement: words,
    querySelectorAll: () => [...talk.children.filter(child => child.dataset.layer), ...others],
  },
  addEventListener: (name, act, capture) => { if (name === 'keydown' && capture) pressed = act; },
  requestAnimationFrame: act => act(),
});

const { selectionExport, fileName, nodeKeys, sizeFor, target } = await import('./selection-export.js');

const card = (id, x) => ({ key: id, thing: id, at: [x, 100], area: [-80, -30, 160, 60], shapes: [] });
const scene = { nodes: [card('form', 100), card('confirm', 400), { key: 'l1', thing: 'l1', at: [250, 100], area: [0, 0, 1, 1], shapes: [] }, card('chart', 900), { key: 'chart/slice', at: [900, 100], area: [0, 0, 1, 1], shapes: [] }] };
const told = (rev = 4, doc = 'd1') => ({
  type: 'stage', doc, rev, surfaces: [{ id: 's', title: 'Sign-up' }],
  shown: [{ id: 's', title: 'Sign-up', scene, names: { form: 'Form', confirm: 'Confirm', chart: 'Budget' }, embeds: { chart: 'pie' } }],
});
const order = (more = {}) => ({ type: 'export', id: 7, doc: 'd1', rev: 4, surface: 's', things: ['form', 'confirm'], keys: ['form', 'confirm', 'l1'], to: 'file', ...more });

let log, refuse, lit;
const blob = { type: 'image/png' };
const view = () => ({ id: 's', names: told().shown[0].names, pointed: new Set(), meaning: key => ({ id: key.split('~')[0], part: key.includes('~') ? 'part' : undefined }), light: key => lit.push(key) });
let only;
const press = (key, more = {}) => { let passed = true; pressed({ key, ...more, preventDefault() {}, stopImmediatePropagation() { passed = false; } }); return passed; };
const line = () => talk.children.find(child => child.id === 'ready');
const settled = () => new Promise(done => setTimeout(done, 0));

beforeEach(() => {
  [log, refuse, lit, others] = [[], false, [], []];
  only = view();
  words.value = '';
  document.activeElement = words;
  selectionExport.settle('leave');
  selectionExport.start({
    send: message => { log.push(['send', message]); return true; },
    notice: text => log.push(['notice', text]),
    views: () => new Map([['s', only]]),
    plan: (_, { width, padding } = {}) => ({ crop: [20, 70, 460, 60], width: width ?? 460, height: width ? 60 * 2 + 2 * padding : 60 }),
    paint: async (painted, options) => { log.push(['paint', painted, options]); return blob; },
    copy: async copied => { if (refuse) throw new Error('not focused'); log.push(['copy', copied]); },
    save: (saved, name) => log.push(['save', saved, name]),
  });
  selectionExport.hear(told());
});
const sent = () => log.filter(([what]) => what === 'send').map(([, message]) => message);
const did = what => log.filter(([name]) => name === what);

test('the menu on a thing is about that thing, or about everything pointed at if it is one of them', () => {
  const at = thing => ({ view: only, node: thing && { key: thing, thing } });
  expect(target(at('form'))).toEqual({ surface: 's', things: ['form'], label: 'Form' });
  expect(target(at('l1'))).toEqual({ surface: 's', things: ['l1'], label: 'This thing' });
  // Nothing is pointed at, so empty canvas offers nothing.
  expect(target(at(null))).toBe(null);
  expect(target({ view: null })).toBe(null);
  only.pointed = new Set(['form', 'confirm', 'confirm~1']);
  // One of the pointed things stands for all of them, each once, also where only a part is pointed at.
  expect(target(at('confirm'))).toEqual({ surface: 's', things: ['form', 'confirm'], label: '2 things' });
  // Another thing is meant alone.
  expect(target(at('chart'))).toEqual({ surface: 's', things: ['chart'], label: 'Budget' });
  expect(target(at(null))).toEqual({ surface: 's', things: ['form', 'confirm'], label: '2 things' });
  only.pointed = new Set(['form']);
  expect(target(at('form')).things).toEqual(['form']);
  expect(selectionExport.items(at('form')).items.map(item => item.label)).toEqual(['Copy as a picture', 'Save as a picture']);
  expect(selectionExport.items({ view: null })).toBe(null);
});

test('a picture is two pixels a unit with a margin, and no side is longer than 4096', () => {
  expect(sizeFor(460, 60)).toEqual({ scale: 2, padding: 48, width: 1016 });
  const wide = sizeFor(4000, 100);
  expect(wide.width).toBe(4096);
  expect(wide.padding).toBe(Math.round(24 * wide.scale));
  // The taller side counts as well.
  expect(sizeFor(100, 4000).scale).toBeCloseTo(4096 / 4048);
});

test('a file is named after the canvas and the thing, or how many things', () => {
  expect(fileName('Sign-up', { form: 'Form' }, ['form'])).toBe('sign-up-form.png');
  expect(fileName('Sign-up', { form: 'Form' }, ['form', 'confirm'])).toBe('sign-up-2-things.png');
  expect(fileName('', {}, ['l1'])).toBe('canvas-thing.png');
  expect(fileName('Größe & Maß', { a: '../../etc' }, ['a'])).toBe('größe-maß-etc.png');
});

test('an embed brings what it shows', () => {
  expect(nodeKeys(told().shown[0], ['form', 'chart'])).toEqual(['form', 'chart', 'chart/slice']);
  expect(nodeKeys(told().shown[0], ['form'])).toEqual(['form']);
});

test('an order to save paints the things with what comes along, saves once and says so', async () => {
  await selectionExport.hear(order());
  expect(did('paint')).toEqual([['paint', scene, { keys: ['form', 'confirm', 'l1'], width: 1016, padding: 48 }]]);
  expect(did('save')).toEqual([['save', blob, 'sign-up-2-things.png']]);
  expect(sent()).toEqual([{ type: 'exported', id: 7, doc: 'd1', rev: 4, ok: true, text: "Saved sign-up-2-things.png to the person's downloads: 2 things, 1016 by 216 pixels." }]);
  expect(did('notice')).toEqual([['notice', 'Saved sign-up-2-things.png']]);
  expect(lit).toEqual(['form', 'confirm', 'l1']);
});

test('an order to copy puts the picture on the clipboard', async () => {
  await selectionExport.hear(order({ to: 'clipboard', things: ['form'], keys: ['form'] }));
  expect(did('copy')).toEqual([['copy', blob]]);
  expect(did('save')).toEqual([]);
  expect(sent()[0]).toMatchObject({ id: 7, ok: true, text: "Copied a picture to the person's clipboard: one thing, 1016 by 216 pixels." });
  expect(line()).toBe(undefined);
});

test('an order for another canvas, or for this one as it no longer is, makes no picture', async () => {
  await selectionExport.hear(order({ doc: 'd2' }));
  await selectionExport.hear(order({ id: 8, rev: 3 }));
  expect(did('paint')).toEqual([]);
  expect(did('save')).toEqual([]);
  expect(sent().map(({ id, ok }) => [id, ok])).toEqual([[7, false], [8, false]]);
  // The person hears why, because an order from the menu has nobody else to tell them.
  expect(did('notice').map(([, text]) => text)).toEqual(['This window shows another canvas. Nothing was exported.', 'The canvas changed before the picture was made. Nothing was exported; ask again.']);
  // A surface that this window does not show cannot be painted here.
  await selectionExport.hear(order({ id: 9, surface: 'k' }));
  expect(sent()[2]).toMatchObject({ id: 9, ok: false });
  expect(did('save')).toEqual([]);
});

test('an order that is ahead of what this window was told waits for that telling', async () => {
  await selectionExport.hear(order({ rev: 5 }));
  expect([did('paint'), sent()]).toEqual([[], []]);
  selectionExport.hear(told(5));
  await settled();
  expect(did('save').length).toBe(1);
  expect(sent()).toEqual([expect.objectContaining({ id: 7, rev: 5, ok: true })]);
  // If the canvas has moved on past it, it is not made.
  await selectionExport.hear(order({ id: 8, rev: 6 }));
  selectionExport.hear(told(7));
  await settled();
  expect(did('save').length).toBe(1);
  expect(sent()[1]).toMatchObject({ id: 8, ok: false });
});

test('another canvas that is opened while it paints gets no picture of this one', async () => {
  let release;
  selectionExport.start({ paint: () => new Promise(done => { release = () => done(blob); }) });
  const making = selectionExport.hear(order());
  selectionExport.hear(told(1, 'd2'));
  release();
  await making;
  expect(did('save')).toEqual([]);
  expect(sent()).toEqual([expect.objectContaining({ id: 7, ok: false })]);
});

test('a clipboard that refuses keeps the picture for one key', async () => {
  refuse = true;
  await selectionExport.hear(order({ to: 'clipboard' }));
  expect(sent()[0]).toMatchObject({ id: 7, ok: true });
  expect(sent()[0].text).toContain('presses Enter to copy it');
  expect(line().children[0].textContent).toBe('The picture is ready.');
  expect(line().children[1].children.map(button => button.textContent)).toEqual(['Copy · enter', 'Save · shift enter', 'Leave it · esc']);
  expect(line().attributes['data-layer']).toBe(40);
  // A right click on the line does not bring the browser's own menu.
  let kept = 0;
  line().tell('contextmenu', { preventDefault: () => kept++ });
  expect(kept).toBe(1);

  // Enter with words in the field sends the words, and from another field it means that field.
  words.value = 'make it red';
  expect(press('Enter')).toBe(true);
  words.value = '';
  document.activeElement = element('input');
  expect(press('Enter')).toBe(true);
  document.activeElement = words;
  // The question of what the assistant may do comes first.
  others = [{ dataset: { layer: '40' } }];
  expect(press('Enter')).toBe(true);
  others = [];
  expect(did('copy')).toEqual([]);

  refuse = false;
  expect(press('Enter')).toBe(false);
  await settled();
  expect(did('copy')).toEqual([['copy', blob]]);
  expect(line()).toBe(undefined);
  expect(press('Enter')).toBe(true);
});

test('a picture that waits goes when another canvas is opened, and is not offered on it', async () => {
  refuse = true;
  await selectionExport.hear(order({ to: 'clipboard' }));
  expect(selectionExport.waiting).toBe(true);
  selectionExport.hear(told(1, 'd2'));
  expect([line(), selectionExport.waiting]).toEqual([undefined, false]);
  expect(press('Enter')).toBe(true);
  expect(did('copy')).toEqual([]);

  // A clipboard that refuses only after the other canvas is there leaves no line on it either.
  selectionExport.hear(told());
  let fail;
  selectionExport.start({ copy: () => new Promise((_, failed) => { fail = () => failed(new Error('not focused')); }) });
  const making = selectionExport.hear(order({ to: 'clipboard' }));
  await settled();
  selectionExport.hear(told(1, 'd2'));
  fail();
  await making;
  expect([line(), selectionExport.waiting]).toEqual([undefined, false]);
  expect(sent().at(-1)).toMatchObject({ id: 7, ok: false });
});

test('a copy that is through after another canvas was opened is answered for the canvas it is of', async () => {
  let pass;
  selectionExport.start({ copy: () => new Promise(done => { pass = done; }) });
  const making = selectionExport.hear(order({ to: 'clipboard' }));
  await settled();
  selectionExport.hear(told(1, 'd2'));
  pass();
  await making;
  expect(sent().at(-1)).toMatchObject({ id: 7, doc: 'd1', rev: 4, ok: true });
});

test('an older picture whose first copy is refused late leaves the newer one that waits', async () => {
  // The older one takes long to paint; the newer one is made and refused the clipboard in the meantime.
  let release;
  selectionExport.start({ copy: () => Promise.reject(new Error('not focused')), paint: () => new Promise(done => { release = () => done(blob); }) });
  const older = selectionExport.hear(order({ to: 'clipboard' }));
  selectionExport.start({ paint: async () => blob });
  await selectionExport.hear(order({ id: 8, to: 'clipboard', things: ['form'], keys: ['form'] }));
  const newer = line();
  release();
  await older;
  expect(line()).toBe(newer);
  expect(sent().at(-1)).toMatchObject({ id: 7, ok: false });
  press('Enter', { shiftKey: true });
  expect(did('save').at(-1)[2]).toBe('sign-up-form.png');
});

test('a late refusal of an older picture leaves the newer one that waits', async () => {
  refuse = true;
  await selectionExport.hear(order({ to: 'clipboard' }));
  let fail;
  selectionExport.start({ copy: () => new Promise((_, failed) => { fail = () => failed(new Error('not focused')); }) });
  press('Enter');
  // A newer picture waits on the same canvas before the retry of the older one fails.
  selectionExport.start({ copy: () => Promise.reject(new Error('not focused')) });
  await selectionExport.hear(order({ id: 8, to: 'clipboard', things: ['form'], keys: ['form'] }));
  const newer = line();
  fail();
  await settled();
  expect(line()).toBe(newer);
  press('Enter', { shiftKey: true });
  expect(did('save').at(-1)[2]).toBe('sign-up-form.png');

  // And on another canvas, the late refusal of a picture of the first one takes nothing away.
  selectionExport.hear(told());
  await selectionExport.hear(order({ to: 'clipboard' }));
  selectionExport.start({ copy: () => new Promise((_, failed) => { fail = () => failed(new Error('not focused')); }) });
  press('Enter');
  selectionExport.hear(told(1, 'd2'));
  const before = did('notice').length;
  fail();
  await settled();
  expect([line(), did('notice').length]).toEqual([undefined, before]);
});

test('the file is named after the canvas as Home names it: the first title in view', async () => {
  const two = told();
  two.surfaces = [{ id: 'p', title: 'Plan' }, { id: 's', title: 'Sign-up' }];
  selectionExport.hear({ ...two, rev: 4 });
  await selectionExport.hear(order());
  expect(did('save')[0][2]).toBe('sign-up-2-things.png');
});

test('the picture that waits can be saved instead, or left', async () => {
  refuse = true;
  await selectionExport.hear(order({ to: 'clipboard' }));
  expect(press('Enter', { shiftKey: true })).toBe(false);
  expect(did('save')).toEqual([['save', blob, 'sign-up-2-things.png']]);
  expect(line()).toBe(undefined);

  await selectionExport.hear(order({ to: 'clipboard' }));
  line().children[1].children[2].tell('click');
  expect([line(), selectionExport.waiting, did('save').length]).toEqual([undefined, false, 1]);
  await selectionExport.hear(order({ to: 'clipboard' }));
  expect(press('Escape')).toBe(false);
  expect(press('Escape')).toBe(true);
});

test('taking a picture asks the server, which knows what comes along', () => {
  expect(selectionExport.take('clipboard', 's', ['form'])).toBe(true);
  expect(sent()).toEqual([{ type: 'export', surface: 's', things: ['form'], to: 'clipboard' }]);
  // Without things it is what is pointed at.
  expect(selectionExport.take('file')).toBe(false);
  expect(did('notice')).toEqual([['notice', 'Point at something first.']]);
  only.pointed = new Set(['form', 'confirm']);
  expect(selectionExport.selected()).toEqual([{ surface: 's', id: 'form' }, { surface: 's', id: 'confirm' }]);
  selectionExport.take('file');
  expect(sent()[1]).toEqual({ type: 'export', surface: 's', things: ['form', 'confirm'], to: 'file' });
});
