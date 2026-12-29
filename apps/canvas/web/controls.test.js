// The settings sheet on a page that only pretends to be one.
import { afterAll, beforeEach, expect, test } from 'bun:test';

let timers = [], layers = [];
let resized = null, observed = null;
const rootStyle = new Map();
const listeners = {}, stored = new Map();
function element(tag = '') {
  const on = {}, classes = new Set(), attributes = new Map();
  const node = {
    tagName: tag.toUpperCase(), children: [], textContent: '', value: '', hidden: false, disabled: false, parent: null,
    classList: { add: c => classes.add(c), remove: c => classes.delete(c), contains: c => classes.has(c), toggle: (c, to) => (to ?? !classes.has(c) ? classes.add(c) : classes.delete(c)) },
    setAttribute: (name, value) => { attributes.set(name, value); if (name === 'class') value.split(' ').forEach(c => classes.add(c)); },
    getAttribute: name => attributes.get(name) ?? null,
    removeAttribute: name => attributes.delete(name),
    get parentNode() { return node.parent; },
    addEventListener: (name, act) => { (on[name] ??= []).push(act); },
    tell: (name, event = {}) => (on[name] || []).forEach(act => act({ target: node, preventDefault() {}, stopPropagation() {}, ...event })),
    append(...more) { for (const child of more) { child.parent = node; node.children.push(child); } },
    replaceChildren(...more) { node.children = []; node.append(...more); },
    insertBefore(child) { node.append(child); },
    contains: other => { for (let at = other; at; at = at.parent) if (at === node) return true; return false; },
    closest: selector => { for (let at = node; at; at = at.parent) if (selector === '[hidden]' ? at.hidden : selector === '[data-keeps-focus]' && at.getAttribute?.('data-keeps-focus') !== null) return at; return null; },
    // Parts that other test files left in the shared sheet look for a line of their rows; there is none here.
    querySelector: () => null,
    querySelectorAll: () => all(node).filter(n => ['BUTTON', 'INPUT'].includes(n.tagName) && !n.disabled && n.getAttribute('tabindex') !== '-1'),
    focus() { document.activeElement = node; },
    blur() { document.activeElement = document.body; node.tell('blur'); },
  };
  return node;
}
const all = node => node.children.flatMap(child => [child, ...all(child)]);
const elements = {};
const $ = id => (elements[id] ??= element('div'));
const find = (root, test) => all(root).find(test);

// Other files' tests wait with the real clock and ask whether sizes can be watched, so both are given back.
const clock = globalThis.setTimeout, observer = globalThis.ResizeObserver;
afterAll(() => { globalThis.setTimeout = clock; globalThis.ResizeObserver = observer; });

Object.assign(globalThis, {
  document: { documentElement: { style: { setProperty: (name, value) => rootStyle.set(name, value) } }, querySelectorAll: () => layers, getElementById: $, createElement: element, createElementNS: (_, tag) => element(tag), body: element('body'), activeElement: null, visibilityState: 'visible' },
  localStorage: { getItem: key => stored.get(key) ?? null, setItem: (key, value) => stored.set(key, value), removeItem: key => stored.delete(key) },
  addEventListener: (name, act) => { listeners[name] = act; },
  setTimeout: act => timers.push(act),
  ResizeObserver: class { constructor(act) { resized = act; } observe(node) { observed = node; } },
});

const { controls, note, when, STOPS } = await import('./controls.js');
let sent = [], accepts = true, noticed = [], held = 0;
$('dock').offsetWidth = 56;
controls.start({ send: message => accepts && Boolean(sent.push(message)), notice: text => noticed.push(text), hold: () => held++ });
// The page has the dock in the row of the words. The sheet is built, and lies over the page.
const dock = $('dock'), [sheet] = document.body.children, [scroller] = sheet.children;
const words = $('words');
const key = event => { let stopped = false; listeners.keydown({ preventDefault() {}, stopImmediatePropagation() { stopped = true; }, ...event }); return stopped; };

const option = (applies, more = {}) => ({ applies, from: 'default', flag: '--port N', command: '--port 8790', ...more });
const settings = (more = {}) => ({
  type: 'settings',
  values: { port: 8790, thinking: 'low', quiet: false },
  capabilities: { saves: true, file: 'settings.json', options: { port: option('next-start'), thinking: option('next-start', { choices: ['low', 'high'] }), quiet: option('live'), file: option('fixed') } },
  ...more,
});

beforeEach(() => {
  controls.close();
  [sent, accepts, noticed, timers, layers, held] = [[], true, [], [], [], 0];
  document.activeElement = words;
  controls.hear(settings());
});

test('the line under a setting says when a change of it counts', () => {
  expect(note(option('live'), 1, true)).toBe('');
  expect(note(option('fixed', { from: 'command-line' }), 'a', true)).toBe('');
  expect(note(option('next-start'), 8790, true)).toBe('');
  expect([when(option('next-start')), when(option('live')), when(option('fixed'))]).toEqual(['next start', '', '']);
  expect(note(option('next-start', { next: 9000 }), 8790, true)).toBe('Running now: 8790.');
  expect(note(option('next-start', { from: 'command-line', next: 9000 }), 9100, true)).toBe('Set on the command line for this run: 9100. Your choice applies from the next start without it.');
  expect(note(option('next-start', { from: 'command-line' }), null, false)).toBe('Set on the command line for this run: none.');
  expect(note(option('next-start'), 8790, false)).toBe('Nothing is saved in this run, so this is set on the command line.');
  expect(note(option('live', { from: 'command-line' }), 1, true)).toContain('applies at once');
});

test('sections come in their order and are built at the first opening only', () => {
  const mounted = [];
  controls.section({ id: 'late', title: 'Late', order: 800, mount: () => { mounted.push('late'); } });
  controls.section({ id: 'b', title: 'B', order: 100, mount: () => { mounted.push('b'); } });
  controls.section({ id: 'a', title: 'A', order: 100, mount: () => { mounted.push('a'); return state => mounted.push(state.values.port); } });
  expect(mounted).toEqual([]);
  controls.open();
  // Another test file may have left a part of its own in the shared sheet: only these three are looked at.
  expect(scroller.children.map(section => section.getAttribute('data-section')).filter(id => ['a', 'b', 'late'].includes(id))).toEqual(['a', 'b', 'late']);
  expect(mounted).toEqual(['late', 'b', 'a', 8790].sort((x, y) => ['a', 'b', 'late', 8790].indexOf(x) - ['a', 'b', 'late', 8790].indexOf(y)));
  controls.close();
  controls.open();
  expect(mounted.filter(name => name === 'a')).toHaveLength(1);
  // A section that comes while the sheet is open is there at once.
  controls.section({ id: 'now', title: 'Now', order: 50, mount: () => { mounted.push('now'); } });
  expect(scroller.children[0].getAttribute('data-section')).toBe('now');
});

test('a change is answered to whoever asked, and nobody else', async () => {
  const first = controls.configure({ port: 9000 });
  const second = controls.configure({ port: 'many' });
  expect(sent.map(({ type, patch }) => [type, patch.port])).toEqual([['configure', 9000], ['configure', 'many']]);
  let done = null;
  first.then(state => { done = state; });
  // What another window changed is not the answer.
  controls.hear(settings());
  await null;
  expect(done).toBe(null);
  controls.hear(settings({ reply: sent[0].id, values: { port: 8790, thinking: 'high' } }));
  expect((await first).values.thinking).toBe('high');
  controls.hear({ type: 'settings', reply: sent[1].id, error: { key: 'port', text: 'A port is a number.' } });
  expect(await second.catch(problem => problem)).toEqual({ key: 'port', text: 'A port is a number.' });
  // A refusal changes nothing that is known.
  expect(controls.settings.values.thinking).toBe('high');
  accepts = false;
  expect((await controls.configure({ port: 1 }).catch(problem => problem)).text).toBe('The canvas is not running.');
  expect(controls.hear({ type: 'stage' })).toBe(false);
});

test('a row shows what the server says and asks it for every change', async () => {
  let rows;
  controls.section({ id: 'rows', title: 'Rows', order: 1, mount(body, { field }) {
    rows = [field({ kind: 'choice', label: 'Thinking', key: 'thinking', options: [{ value: 'high', label: 'High' }] }), field({ kind: 'text', label: 'Port', key: 'port' }), field({ kind: 'toggle', label: 'Quiet', key: 'quiet' }), field({ kind: 'info', label: 'File', key: 'file', empty: 'Nothing is saved' }), field({ kind: 'text', label: 'Gone', key: 'gone' })];
    body.append(...rows);
    return state => rows.forEach(row => row.show(state));
  } });
  controls.open();
  const [thinking, port, quiet, file, gone] = rows;
  const part = (row, name) => find(row, node => node.classList.contains(name));
  const pills = part(thinking, 'controls-pills').children;
  expect(pills.map(pill => [pill.textContent, pill.getAttribute('aria-checked'), pill.getAttribute('tabindex')])).toEqual([['low', 'true', '0'], ['High', 'false', '-1']]);
  expect(part(file, 'controls-value').textContent).toBe('Nothing is saved');
  expect(part(file, 'controls-chip').textContent).toBe('--port N');
  expect(part(quiet, 'controls-chip').hidden).toBe(true);
  expect(gone.hidden).toBe(true);
  // The choice does not move before the server has answered, and then shows what will run next.
  pills[1].tell('click');
  expect(pills[1].getAttribute('aria-checked')).toBe('false');
  const answer = settings({ reply: sent[0].id });
  answer.capabilities.options.thinking.next = 'high';
  controls.hear(answer);
  expect(pills[1].getAttribute('aria-checked')).toBe('true');
  expect(part(thinking, 'controls-note').textContent).toBe('Running now: low.');
  // A refusal stands under its row.
  const input = part(port, 'controls-text');
  input.value = 'many';
  input.tell('keydown', { key: 'Enter' });
  expect(sent[1].patch).toEqual({ port: 'many' });
  controls.hear({ type: 'settings', reply: sent[1].id, error: { key: 'port', text: 'A port is a number.' } });
  await null; await null;
  expect(part(port, 'controls-error').textContent).toBe('A port is a number.');
  input.value = '';
  input.tell('change');
  expect(sent[2].patch).toEqual({ port: null });
  part(quiet, 'controls-switch').tell('click');
  expect(sent[3].patch).toEqual({ quiet: true });
  // Without a place to save, a setting of the next start cannot be chosen.
  const unsaved = settings();
  unsaved.capabilities.saves = false;
  controls.hear(unsaved);
  expect([pills[0].disabled, input.disabled, part(quiet, 'controls-switch').disabled]).toEqual([true, true, false]);
});

test('the dock has the one button that opens the sheet, and more can join it', () => {
  const [opener] = dock.children;
  expect([opener.getAttribute('data-action'), opener.getAttribute('aria-pressed'), opener.getAttribute('aria-label')]).toEqual(['settings', 'false', 'Settings']);
  opener.tell('click');
  expect([controls.isOpen, sheet.classList.contains('on'), opener.getAttribute('aria-pressed')]).toEqual([true, true, 'true']);
  // The focus stays in the words, so that dictation goes on.
  expect(document.activeElement).toBe(words);
  opener.tell('click');
  expect(controls.isOpen).toBe(false);
  let muted = false, ran = 0;
  const mute = controls.action({ id: 'mute', label: 'Mute', glyph: '<path d="M4 4l16 16"/>', run: () => ran++, state: () => ({ on: muted, label: muted ? 'Unmute' : 'Mute' }) });
  const button = dock.children.find(b => b.getAttribute('data-action') === 'mute');
  expect(dock.children.map(b => b.getAttribute('data-action'))).toEqual(['settings', 'mute']);
  button.tell('click');
  muted = true;
  mute.refresh();
  expect([ran, button.getAttribute('aria-label'), button.classList.contains('on')]).toEqual([1, 'Unmute', true]);
  // A plain button has neither a state nor a word.
  expect([button.getAttribute('data-state'), button.getAttribute('data-says')]).toEqual([null, null]);
});

test('the dock says how wide it is, and again whenever a button or a word changes that', () => {
  expect(observed).toBe(dock);
  expect(rootStyle.get('--dock-width')).toBe('56px');
  dock.offsetWidth = 188;
  resized();
  expect(rootStyle.get('--dock-width')).toBe('188px');
});

test('a button of the dock can say which of several states it is in, and a word beside its glyph', () => {
  let now = { is: 'ringing', says: 'Connecting' };
  const call = controls.action({ id: 'state-test', label: 'Talk', glyph: '', run() {}, state: () => now });
  const button = dock.children.find(b => b.getAttribute('data-action') === 'state-test');
  expect([button.getAttribute('data-state'), button.getAttribute('data-says')]).toEqual(['ringing', 'Connecting']);
  // A state without a word takes the word away, so that the button is round again.
  now = { is: 'off', says: '' };
  call.refresh();
  expect([button.getAttribute('data-state'), button.getAttribute('data-says')]).toEqual(['off', null]);
});

test('the key opens the sheet with the focus in it, and Escape gives it back to the words', () => {
  expect(key({ key: 'Escape' })).toBe(false);
  expect(key({ key: ',', ctrlKey: true })).toBe(true);
  expect(controls.isOpen).toBe(true);
  expect(sheet.contains(document.activeElement)).toBe(true);
  // Tab goes round the controls and is not left for the canvas, which changes the surface with it.
  const first = document.activeElement;
  expect(key({ key: 'Tab' })).toBe(true);
  expect(document.activeElement).not.toBe(first);
  expect(sheet.contains(document.activeElement)).toBe(true);
  expect(key({ key: 'Tab', shiftKey: true })).toBe(true);
  expect(document.activeElement).toBe(first);
  expect(key({ key: 'Escape' })).toBe(true);
  expect([controls.isOpen, document.activeElement]).toEqual([false, words]);
  // With the focus in the words, Tab is the canvas's.
  controls.open();
  expect(key({ key: 'Tab' })).toBe(false);
});

test('what only this browser cares about stays in it', () => {
  const seen = [];
  controls.prefs.watch('theme', value => seen.push(value));
  expect(controls.prefs.get('theme', 'dark')).toBe('dark');
  controls.prefs.set('theme', 'light');
  expect([controls.prefs.get('theme', 'dark'), stored.get('theme'), seen]).toEqual(['light', 'light', ['light']]);
  controls.prefs.set('theme', null);
  expect(controls.prefs.get('theme')).toBe(null);
});

test('what is being typed stays through news, and a click elsewhere asks for it', async () => {
  let rows;
  controls.section({ id: 'typed', title: 'Typed', order: 2, mount(body, { field }) {
    rows = [field({ kind: 'text', label: 'Port', key: 'port' }), field({ kind: 'toggle', label: 'Quiet', key: 'quiet' }), field({ kind: 'choice', label: 'Pace', key: 'pace' })];
    body.append(...rows);
    return state => rows.forEach(row => row.show(state));
  } });
  controls.open({ section: 'typed' });
  const part = (row, name) => find(row, node => node.classList.contains(name));
  const input = part(rows[0], 'controls-text'), quiet = part(rows[1], 'controls-switch');
  input.tell('mousedown');
  input.focus();
  input.value = '90';
  // News of something else, from this page or another, leaves the unfinished number alone.
  controls.hear(settings({ values: { port: 8790, thinking: 'high', quiet: true } }));
  expect(input.value).toBe('90');
  // A field that nothing was typed in follows the news.
  input.value = '8790';
  controls.hear(settings({ values: { port: 9000, thinking: 'low', quiet: false } }));
  expect(input.value).toBe('9000');
  // A click on another control ends the typing: the number is asked for, once, and the field is left.
  input.value = '9100';
  listeners.pointerdown({ target: quiet });
  expect([sent.length, sent[0].patch, document.activeElement === input]).toEqual([1, { port: '9100' }, false]);
  input.tell('change');
  expect(sent.length).toBe(1);
  controls.hear(settings({ reply: sent[0].id, values: { port: 9100, thinking: 'low', quiet: false } }));
  await null; await null; await null;
  // Enter gives the focus back to whoever came with the pointer, and leaves it to whoever came with Tab.
  input.tell('mousedown');
  input.focus();
  input.value = '9200';
  input.tell('keydown', { key: 'Enter' });
  expect([sent[1].patch, document.activeElement === input]).toEqual([{ port: '9200' }, false]);
  controls.hear(settings({ reply: sent[1].id, values: { port: 9200, thinking: 'low', quiet: false } }));
  await null; await null; await null;
  input.focus();
  input.value = '9300';
  input.tell('keydown', { key: 'Enter' });
  expect([sent[2].patch, document.activeElement]).toEqual([{ port: '9300' }, input]);
  // A click in the field itself is not one elsewhere.
  input.value = '9400';
  listeners.pointerdown({ target: input });
  expect(document.activeElement).toBe(input);

  // A setting that changes at once shows what runs, also when the next start would use something else.
  const given = settings({ values: { port: 8790, thinking: 'low', quiet: true, pace: 'brisk' } });
  given.capabilities.options.quiet = option('live', { from: 'command-line', next: false });
  given.capabilities.options.pace = option('live', { from: 'command-line', next: 'calm', choices: ['calm', 'brisk'] });
  controls.hear(given);
  const pills = part(rows[2], 'controls-pills').children;
  expect([quiet.getAttribute('aria-checked'), pills.map(pill => pill.getAttribute('aria-checked'))]).toEqual(['true', ['false', 'true']]);
  quiet.tell('click');
  expect(sent.at(-1).patch).toEqual({ quiet: false });

  // After the arrows have gone to another choice, Tab still goes on from that group and not from the top.
  const order = sheet.querySelectorAll();
  const stop = order.find(node => node.parentNode === pills[0].parentNode);
  pills[0].focus();
  expect(order.includes(pills[0])).toBe(false);
  expect(key({ key: 'Tab' })).toBe(true);
  expect(document.activeElement).toBe(order[(order.indexOf(stop) + 1) % order.length]);
  pills[0].focus();
  key({ key: 'Tab', shiftKey: true });
  expect(document.activeElement).toBe(order[order.indexOf(stop) - 1]);
});

test('an older picture of the settings does not replace a newer one, and whoever asked is still answered', async () => {
  controls.hear(settings({ run: 1, revision: 1 }));
  const asked = controls.configure({ port: 9001 });
  controls.hear(settings({ run: 1, revision: 3, values: { port: 9002, thinking: 'low', quiet: false } }));
  controls.hear(settings({ run: 1, revision: 2, reply: sent[0].id, values: { port: 9001, thinking: 'low', quiet: false } }));
  expect((await asked).values.port).toBe(9002);
  expect(controls.settings.values.port).toBe(9002);
  // A canvas that was started again counts from the beginning.
  controls.hear(settings({ run: 2, revision: 0 }));
  expect(controls.settings.values.port).toBe(8790);
  // A follower that fails does not keep the answer from whoever asked.
  const end = controls.watch(() => { throw new Error('follower'); });
  const again = controls.configure({ port: 9003 });
  expect(() => controls.hear(settings({ run: 2, revision: 1, reply: sent[1].id }))).toThrow('follower');
  end();
  expect((await again).revision).toBe(1);
});

test('a save that names the picture it began from is refused with the newer one when it comes too late', async () => {
  controls.hear(settings({ run: 3, revision: 4 }));
  const told = [], end = controls.watch(state => told.push(state.revision));
  const asked = controls.configure({ thinking: 'high' }, controls.settings.revision);
  expect(sent.at(-1)).toMatchObject({ type: 'configure', patch: { thinking: 'high' }, revision: 4 });
  // Without one, a save says nothing about what it began from, and is made whatever happened since.
  controls.configure({ quiet: true }).catch(() => {});
  expect('revision' in sent.at(-1)).toBe(false);
  const error = { key: 'thinking', text: 'This was changed elsewhere.', stale: true };
  controls.hear(settings({ run: 3, revision: 6, reply: sent.at(-2).id, error, values: { port: 8790, thinking: 'low', quiet: true } }));
  // The settings are the newer ones before whoever asked hears of the refusal.
  expect(controls.settings.revision).toBe(6);
  expect(told).toEqual([6]);
  expect(await asked.catch(refused => refused)).toEqual(error);
  expect(controls.settings.values.quiet).toBe(true);
  end();
});

test('Escape is left to what lies over the sheet, and a key of the sheet holds dictated words back', () => {
  controls.open();
  layers = [{ getAttribute: () => '40' }, sheet];
  expect([key({ key: 'Escape', target: words }), controls.isOpen, held]).toEqual([false, true, 0]);
  layers = [sheet];
  expect(sheet.getAttribute('data-layer')).toBe(30);
  expect([key({ key: 'Escape', target: words }), controls.isOpen, held]).toEqual([true, false, 1]);
  expect(sheet.getAttribute('data-layer')).toBe(null);
  expect([key({ key: ',', ctrlKey: true, target: words }), held]).toEqual([true, 2]);
  // What is being composed is not a key of the sheet's.
  expect(key({ key: ',', ctrlKey: true, isComposing: true })).toBe(false);
  controls.close();
  // The key gives the keyboard to the first row, and Tab stays in the sheet.
  key({ key: ',', ctrlKey: true });
  expect(document.activeElement).toBe(scroller.children[0].children[0].children[0]);
  expect([key({ key: 'Tab' }), sheet.contains(document.activeElement)]).toEqual([true, true]);
});

test('a click on the canvas gives the focus back to the words, whatever of the sheet had it', () => {
  controls.open({ focus: true });
  const [first, second] = sheet.querySelectorAll();
  expect(document.activeElement).toBe(first);
  // A click on another control of the sheet leaves the keyboard where it is.
  listeners.pointerdown({ target: second });
  expect(document.activeElement).toBe(first);
  listeners.pointerdown({ target: $('canvas') });
  expect(document.activeElement).toBe(words);
  scroller.focus();
  listeners.pointerdown({ target: $('canvas') });
  expect(document.activeElement).toBe(words);
  // Tab stops at nothing that is hidden or taken out of the order, whatever a section puts in.
  expect(STOPS.split(', ').every(stop => stop.endsWith(':not([disabled]):not([tabindex="-1"])'))).toBe(true);
  expect(STOPS).toContain('input:not([type="hidden"])');
});

test('of several changes of one field the last one counts', async () => {
  let row;
  controls.section({ id: 'last', title: 'Last', order: 3, mount(body, { field }) {
    row = field({ kind: 'text', label: 'Port', key: 'port' });
    body.append(row);
    return state => row.show(state);
  } });
  controls.open();
  const input = find(row, node => node.classList.contains('controls-text')), error = find(row, node => node.classList.contains('controls-error'));
  const enter = text => { input.value = text; input.tell('keydown', { key: 'Enter' }); };
  const port = (reply, value, revision) => settings({ run: 7, revision, reply, values: { port: 8790, thinking: 'low', quiet: false }, capabilities: { saves: true, options: { port: option('next-start', { next: value }) } } });
  const settle = async () => { for (let i = 0; i < 4; i++) await null; };
  input.focus();
  // A correction back to what was there is sent while the first change is still on its way.
  enter('9000');
  input.value = '8790';
  input.blur();
  expect(sent.map(message => message.patch.port)).toEqual(['9000', '8790']);
  controls.hear(port(sent[0].id, 9000, 1));
  controls.hear(port(sent[1].id, 8790, 2));
  await settle();
  expect(input.value).toBe('8790');
  // The answer to an older change does not let the newer one be asked for again.
  input.focus();
  enter('9001');
  enter('9002');
  controls.hear(port(sent[2].id, 9001, 3));
  await settle();
  input.blur();
  expect(sent.length).toBe(4);
  // An older refusal that comes late says nothing about what was asked for since.
  input.focus();
  enter('70000');
  enter('9003');
  controls.hear({ type: 'settings', reply: sent[4].id, error: { key: 'port', text: 'Too high.' } });
  await settle();
  expect(error.textContent).toBe('');
  controls.hear({ type: 'settings', reply: sent[5].id, error: { key: 'port', text: 'Taken.' } });
  await settle();
  expect(error.textContent).toBe('Taken.');
});

test('an older answer does not put its value back into a field that was corrected since', async () => {
  let row;
  controls.section({ id: 'corrected', title: 'Corrected', order: 4, mount(body, { field }) {
    row = field({ kind: 'text', label: 'Port', key: 'port' });
    body.append(row);
    return state => row.show(state);
  } });
  controls.open();
  const input = find(row, node => node.classList.contains('controls-text'));
  const enter = text => { input.value = text; input.tell('keydown', { key: 'Enter' }); };
  const port = (reply, value, revision) => settings({ run: 8, revision, reply, values: { port: 8790, thinking: 'low', quiet: false }, capabilities: { saves: true, options: { port: option('next-start', { next: value }) } } });
  const settle = async () => { for (let i = 0; i < 4; i++) await null; };
  controls.hear(port(undefined, 8790, 0));
  const before = sent.length;
  input.focus();
  enter('9000');
  enter('8790');
  // The first answer comes while the field still has the keyboard, and the field is left before the second one.
  controls.hear(port(sent[before].id, 9000, 1));
  await settle();
  expect(input.value).toBe('8790');
  input.blur();
  expect(sent.slice(before).map(message => message.patch.port)).toEqual(['9000', '8790']);
  controls.hear(port(sent[before + 1].id, 8790, 2));
  await settle();
  expect(input.value).toBe('8790');
  // Once the last answer is there, the field follows the news again.
  controls.hear(port(undefined, 9100, 3));
  expect(input.value).toBe('9100');
});

test('a change that comes as its answer and as news is told once', () => {
  const told = [];
  const end = controls.watch(state => told.push(state.revision));
  controls.hear(settings({ run: 9, revision: 1 }));
  controls.hear(settings({ run: 9, revision: 1, reply: 99 }));
  controls.hear(settings({ run: 9, revision: 2 }));
  end();
  expect(told).toEqual([1, 2]);
});

/** The row, the line and the body of a part of the sheet. */
const part = id => {
  const element = scroller.children.find(section => section.getAttribute('data-section') === id);
  const head = find(element, node => node.classList.contains('controls-fold'));
  return { element, head, line: find(head, node => node.classList.contains('controls-summary')), body: element.children[1] };
};
const open = () => scroller.children.filter(section => !section.children[1].hidden).map(section => section.getAttribute('data-section'));

test('the sheet opens folded, one part is open at a time, and a folded part says how it stands', () => {
  controls.section({ id: 'pace', title: 'Pace', order: 5, summary: state => `port ${state.values.port}`, mount(body, { field }) {
    const row = field({ kind: 'text', label: 'Port', key: 'port' });
    body.append(row);
    return state => row.show(state);
  } });
  controls.section({ id: 'plain', title: 'Plain', order: 6, mount() {} });
  controls.open();
  expect(open()).toEqual([]);
  const pace = part('pace'), plain = part('plain');
  expect([pace.head.tagName, pace.head.getAttribute('aria-expanded'), pace.line.textContent, plain.line.textContent]).toEqual(['BUTTON', 'false', 'port 8790', '']);
  // What is folded away is no stop for Tab.
  const input = find(pace.body, node => node.tagName === 'INPUT');
  key({ key: ',', ctrlKey: true });
  key({ key: ',', ctrlKey: true });
  const stops = () => { const seen = []; for (let i = 0; i < 40 && !seen.includes(document.activeElement); i++) { seen.push(document.activeElement); key({ key: 'Tab' }); } return seen; };
  expect(stops().includes(input)).toBe(false);
  pace.head.tell('click');
  expect([open(), pace.head.getAttribute('aria-expanded'), pace.element.classList.contains('open')]).toEqual([['pace'], 'true', true]);
  expect(stops().includes(input)).toBe(true);
  // Opening another one folds this one, and a focus in it goes to its row.
  input.focus();
  plain.head.tell('click');
  expect([open(), pace.head.getAttribute('aria-expanded'), document.activeElement]).toEqual([['plain'], 'false', pace.head]);
  plain.head.tell('click');
  expect(open()).toEqual([]);
  // The line follows the news.
  controls.hear(settings({ values: { port: 9000, thinking: 'low', quiet: false } }));
  expect(pace.line.textContent).toBe('port 9000');
  // Closed and opened again, it is folded again.
  pace.head.tell('click');
  controls.close();
  controls.open();
  expect(open()).toEqual([]);
});

test('opened for a part, the sheet shows that one, and the key gives its row the keyboard', () => {
  controls.open({ section: 'pace' });
  expect([open(), document.activeElement]).toEqual([['pace'], words]);
  // Asked for another part while it is open, it changes to that; asked for nothing, it stays as it is.
  controls.open({ section: 'plain' });
  expect(open()).toEqual(['plain']);
  controls.open();
  expect(open()).toEqual(['plain']);
  controls.close();
  controls.open({ section: 'nowhere' });
  expect(open()).toEqual([]);
  controls.close();
  controls.open({ section: 'pace', focus: true });
  expect(document.activeElement).toBe(part('pace').head);
  controls.close();
  key({ key: ',', ctrlKey: true });
  expect([open(), document.activeElement]).toEqual([[], scroller.children[0].children[0].children[0]]);
});

test('the arrows go from row to row, from the empty words too, and leave written words and choices alone', () => {
  controls.open();
  const heads = scroller.children.map(section => section.children[0].children[0]);
  // Words that are being written keep their arrows.
  words.value = 'two cards';
  expect([key({ key: 'ArrowDown' }), document.activeElement]).toEqual([false, words]);
  words.value = '';
  expect([key({ key: 'ArrowDown' }), document.activeElement]).toEqual([true, heads[0]]);
  expect([key({ key: 'ArrowDown' }), document.activeElement]).toEqual([true, heads[1]]);
  expect([key({ key: 'ArrowUp' }), key({ key: 'ArrowUp' }), document.activeElement]).toEqual([true, true, heads.at(-1)]);
  expect([key({ key: 'ArrowDown' }), document.activeElement]).toEqual([true, heads[0]]);
  // With a modifier they are somebody else's.
  expect(key({ key: 'ArrowDown', altKey: true })).toBe(false);
  // Inside a part they belong to what is in it.
  part('pace').head.tell('click');
  const input = find(part('pace').body, node => node.tagName === 'INPUT');
  input.focus();
  expect([key({ key: 'ArrowDown' }), document.activeElement]).toEqual([false, input]);
  // From the words they begin at the part that is open.
  words.focus();
  const at = heads.indexOf(part('pace').head);
  expect([key({ key: 'ArrowUp' }), document.activeElement]).toEqual([true, heads[at]]);
  words.focus();
  expect([key({ key: 'ArrowDown' }), document.activeElement]).toEqual([true, heads[at + 1]]);
  // What lies over the sheet keeps them, and so does a sheet that is closed.
  layers = [{ getAttribute: () => '40' }];
  expect(key({ key: 'ArrowDown' })).toBe(false);
  layers = [];
  controls.close();
  expect(key({ key: 'ArrowDown' })).toBe(false);
});

test('a row of the Canvas part does its thing at one click, and the sheet makes way for it', () => {
  let linking = false, wasOpen = null, exported = 0;
  const link = controls.row({ id: 'link', label: 'Connect', detail: 'Alt+L', order: 100, run: () => { wasOpen = controls.isOpen; linking = !linking; }, state: () => ({ on: linking, detail: linking ? 'On' : 'Alt+L' }) });
  controls.row({ id: 'save', label: 'Export', detail: 'Ctrl+E', order: 200, stays: true, run: () => exported++ });
  controls.row({ id: 'first', label: 'Home', order: 50, run() {}, state: () => ({ hidden: linking }) });
  controls.open({ section: 'canvas' });
  const canvas = part('canvas');
  expect(scroller.children.filter(section => section.getAttribute('data-section') === 'canvas')).toHaveLength(1);
  expect(canvas.body.children.map(row => [row.getAttribute('data-row'), row.tagName, row.children.map(text => text.textContent)])).toEqual([['first', 'BUTTON', ['Home', '']], ['link', 'BUTTON', ['Connect', 'Alt+L']], ['save', 'BUTTON', ['Export', 'Ctrl+E']]]);
  expect(canvas.line.textContent).toBe('Home · Connect · Export');
  const [home, connect, save] = canvas.body.children;
  // The arrows go through the rows of the open part as well.
  canvas.head.focus();
  key({ key: 'ArrowDown' });
  key({ key: 'ArrowDown' });
  expect(document.activeElement).toBe(connect);
  connect.tell('click');
  expect([wasOpen, controls.isOpen, linking, document.activeElement]).toEqual([false, false, true, words]);
  controls.open({ section: 'canvas' });
  expect([canvas.line.textContent, connect.getAttribute('aria-pressed'), connect.classList.contains('on'), connect.children[1].textContent, home.hidden, save.getAttribute('aria-pressed')]).toEqual(['Connect on', 'true', true, 'On', true, null]);
  // A row that is not there is no step for the arrows.
  canvas.head.focus();
  key({ key: 'ArrowDown' });
  expect(document.activeElement).toBe(connect);
  // A row may keep the sheet open, and what changed elsewhere shows when the page says so.
  save.tell('click');
  expect([exported, controls.isOpen]).toEqual([1, true]);
  linking = false;
  link.refresh();
  controls.refresh();
  expect([canvas.line.textContent, connect.classList.contains('on'), home.hidden]).toEqual(['Home · Connect · Export', false, false]);
});

/** Whether the sheet lets a click through to what it lands on. */
const passes = event => { let stopped = false; sheet.tell('click', { stopPropagation() { stopped = true; }, ...event }); return !stopped; };

test('the second click of a double one does nothing in a sheet that has just moved or closed', () => {
  controls.section({ id: 'still', title: 'Still', order: 7, mount() {} });
  controls.open();
  const still = part('still');
  expect(passes({ detail: 1, timeStamp: 1000 })).toBe(true);
  still.head.tell('click', { detail: 1, timeStamp: 1000 });
  // Another row lies under the pointer now: the click that follows at once is not for it.
  expect(passes({ detail: 2, timeStamp: 1200 })).toBe(false);
  expect(passes({ detail: 1, timeStamp: 1600 })).toBe(true);
  // A pointer that went to another row meant it, however soon. One that only trembled did not.
  still.head.tell('click', { detail: 1, timeStamp: 3000, clientX: 200, clientY: 300 });
  expect([passes({ detail: 1, timeStamp: 3350, clientX: 204, clientY: 360 }), passes({ detail: 2, timeStamp: 3350, clientX: 204, clientY: 305 })]).toEqual([true, false]);
  // The press of a stray click does not take the focus into a field, there or in a sheet that has closed.
  const pressed = event => { let kept = true; sheet.tell('mousedown', { target: { tagName: 'INPUT' }, preventDefault() { kept = false; }, ...event }); return kept; };
  expect([pressed({ detail: 2, timeStamp: 3400, clientX: 201, clientY: 301 }), pressed({ detail: 1, timeStamp: 3400, clientX: 201, clientY: 380 })]).toEqual([false, true]);
  // A key is always meant, and what it folds puts nothing under a pointer.
  still.head.tell('click', { detail: 0, timeStamp: 5000, clientX: 200, clientY: 300 });
  expect([passes({ detail: 0, timeStamp: 5001, clientX: 200, clientY: 300 }), passes({ detail: 1, timeStamp: 5100, clientX: 200, clientY: 300 })]).toEqual([true, true]);
  // The sheet is seen for a moment after it has closed, and takes no click then.
  // A row that opens another part moves the sheet as well, and says with which click.
  controls.open({ section: 'still', from: { detail: 1, timeStamp: 7000, clientX: 200, clientY: 300 } });
  expect([passes({ detail: 2, timeStamp: 7200, clientX: 201, clientY: 301 }), passes({ detail: 1, timeStamp: 7200, clientX: 200, clientY: 380 }), passes({ detail: 1, timeStamp: 7600, clientX: 200, clientY: 300 })]).toEqual([false, true, true]);
  controls.close();
  expect([passes({ detail: 2, timeStamp: 9000 }), pressed({ detail: 1, timeStamp: 9000 })]).toEqual([false, false]);
});

test('the sheet holds still: a part that opens is read from its beginning, and the sheet is not scrolled to it', () => {
  controls.section({ id: 'calm', title: 'Calm', order: 8, mount() {} });
  controls.open();
  const calm = part('calm');
  // Where the row would be if the sheet scrolled, and how far down what it holds was read the last time.
  Object.assign(calm.element, { offsetTop: 300 });
  Object.assign(calm.body, { scrollTop: 140 });
  scroller.scrollTop = 0;
  calm.head.tell('click', { detail: 1, timeStamp: 20000 });
  expect([open(), scroller.scrollTop, calm.body.scrollTop]).toEqual([['calm'], 0, 0]);
  // Opened for a part from elsewhere, it stays as still.
  controls.close();
  controls.open({ section: 'calm' });
  expect([open(), scroller.scrollTop]).toEqual([['calm'], 0]);
  // In a low window the sheet scrolls. Asked for from elsewhere, what the part holds is brought into view; its own row
  // never does that. A sheet that opens anew is read from its top.
  let brought = 0;
  calm.body.scrollIntoView = () => { brought += 1; };
  calm.head.tell('click', { detail: 1, timeStamp: 30000 });
  calm.head.tell('click', { detail: 1, timeStamp: 40000 });
  expect(brought).toBe(0);
  controls.open({ section: 'calm' });
  expect(brought).toBe(1);
  controls.close();
  scroller.scrollTop = 90;
  controls.open();
  expect([open(), scroller.scrollTop]).toEqual([[], 0]);
});

test('the rows of the sheet stand together above what the open part holds, so that none moves when another opens', async () => {
  const css = await Bun.file(new URL('./controls.css', import.meta.url)).text();
  // A part is no box of its own: its row and what it holds are laid out by the sheet, the rows first.
  expect(css).toMatch(/\.controls-section \{ display: contents; \}/);
  expect(css).toMatch(/\.controls-section \.controls-rows \{ order: 1; flex: 1 0 /);
  expect(css).not.toMatch(/\.controls-section\.open \{[^}]*flex/);
  // Folded, the sheet holds as much empty room as an open part takes at least: a low window scrolls no less far then,
  // and the row that folded its part is not pulled away by a sheet that got shorter.
  expect(css).toMatch(/\.controls-scroll\.folded::after \{ content: ""; order: 1; flex: 1 0 160px; margin-top: 8px; \}/);
  expect(css).toMatch(/\.controls-section \.controls-rows \{ order: 1; flex: 1 0 160px; min-height: 0; margin-top: 8px;/);
  controls.section({ id: 'room', title: 'Room', order: 9, mount() {} });
  controls.open();
  const room = part('room');
  expect(scroller.classList.contains('folded')).toBe(true);
  room.head.tell('click', { detail: 1, timeStamp: 50000 });
  expect([open(), scroller.classList.contains('folded')]).toEqual([['room'], false]);
  room.head.tell('click', { detail: 1, timeStamp: 60000 });
  expect([open(), scroller.classList.contains('folded')]).toEqual([[], true]);
});

test('a press that the sheet turned away does not count as having come to a field with the pointer', async () => {
  let row;
  controls.section({ id: 'turned', title: 'Turned', order: 6, mount(body, { field }) {
    row = field({ kind: 'text', label: 'Port', key: 'port' });
    body.append(row);
    return state => row.show(state);
  } });
  controls.open();
  const turned = part('turned'), input = find(row, node => node.classList.contains('controls-text'));
  turned.head.tell('click', { detail: 1, timeStamp: 20000, clientX: 200, clientY: 300 });
  // The field came under the pointer: its press is turned away, and Enter leaves whoever comes with Tab later in it.
  input.tell('mousedown', { detail: 2, timeStamp: 20100, clientX: 200, clientY: 300 });
  input.focus();
  input.value = '9500';
  input.tell('keydown', { key: 'Enter' });
  expect(document.activeElement).toBe(input);
  // A press that was meant brings the pointer's way back.
  input.tell('mousedown', { detail: 1, timeStamp: 21000, clientX: 200, clientY: 300 });
  input.value = '9600';
  input.tell('keydown', { key: 'Enter' });
  expect(document.activeElement === input).toBe(false);
});

test('a click on another row takes the keyboard along from the row that had it', () => {
  controls.section({ id: 'near', title: 'Near', order: 8, mount() {} });
  controls.section({ id: 'far', title: 'Far', order: 9, mount() {} });
  controls.open();
  const near = part('near'), far = part('far');
  near.head.focus();
  far.head.tell('click');
  expect([open(), document.activeElement]).toEqual([['far'], far.head]);
  // The words keep it when they have it.
  words.focus();
  near.head.tell('click');
  expect([open(), document.activeElement]).toEqual([['near'], words]);
});

test('the line of the Canvas part says what its rows say, and one bad line leaves the others standing', () => {
  let name = 'Lamp', lit = false;
  const lamp = controls.row({ id: 'lamp', label: 'Lamp', order: 900, run() {}, state: () => ({ on: lit, label: name }) });
  controls.section({ id: 'broken', title: 'Broken', order: 1, summary: () => { throw new Error('no line'); }, mount() {} });
  controls.open();
  const canvas = part('canvas');
  expect([part('broken').line.textContent, canvas.line.textContent.endsWith('Lamp')]).toEqual(['', true]);
  // The row's own refresh is enough, and the line uses the name the row shows.
  [name, lit] = ['Lantern', true];
  lamp.refresh();
  expect(canvas.line.textContent).toBe('Lantern on');
  lit = false;
  lamp.refresh();
  // A row that comes while the sheet is open is in the line at once.
  controls.row({ id: 'late', label: 'Late', order: 950, run() {} });
  expect(canvas.line.textContent.endsWith('Lantern · Late')).toBe(true);
});

test('a part that folds says in its line what was changed in it', () => {
  let mode = 'quiet';
  controls.section({ id: 'mood', title: 'Mood', order: 8, summary: () => mode, mount() {} });
  controls.open({ section: 'mood' });
  const mood = part('mood');
  expect(mood.line.textContent).toBe('quiet');
  // Changed by the part itself, which tells nobody: the line is asked again when the part folds.
  mode = 'loud';
  mood.head.tell('click');
  expect([mood.head.getAttribute('aria-expanded'), mood.line.textContent]).toEqual(['false', 'loud']);
});

test('the laser and Home are rows of the Canvas part, which makes way for them and says whether the pointer is on', async () => {
  const { canvasRows } = await import('./canvas-rows.js');
  const did = [];
  let pointing = false;
  // The pointer as `laser.js` gives it to a dock: what its button does and how it stands.
  const laser = { button: { run: () => { did.push(['laser', controls.isOpen]); pointing = !pointing; }, state: () => ({ on: pointing, label: pointing ? 'Put the laser pointer away' : 'Laser pointer' }) } };
  const home = { show: () => did.push(['home', controls.isOpen]) };
  let places = 1;
  const switcher = { run: () => did.push(['switcher', controls.isOpen]), state: () => ({ on: false, hidden: places < 2 }) };
  const made = canvasRows({ tools: { active: null, toggle() {} }, pictures: { close() {}, choose() {} }, laser, home, switcher });
  expect(made.map(row => row.id)).toEqual(['connect', 'export', 'laser', 'home', 'switcher']);
  // The names of the other tests' rows are taken, so these come under their own.
  for (const row of made.slice(2)) controls.row({ ...row, id: `real-${row.id}` });
  controls.open({ section: 'canvas' });
  const canvas = part('canvas'), row = id => canvas.body.children.find(one => one.getAttribute('data-row') === `real-${id}`);
  expect(row('laser').children.map(text => text.textContent)).toEqual(['Laser', 'Point at something · Alt+P or say "laser"']);
  expect(row('home').children.map(text => text.textContent)).toEqual(['Home', 'Every canvas you have · the Home key or say "home"']);
  // The sheet closes first, and then the pointer is on.
  row('laser').tell('click');
  expect([did, controls.isOpen, pointing]).toEqual([[['laser', false]], false, true]);
  controls.open({ section: 'canvas' });
  expect([row('laser').getAttribute('aria-pressed'), row('laser').children.map(text => text.textContent), canvas.line.textContent]).toEqual(['true', ['Laser', 'On · Alt+P or say "laser off"'], 'Laser on']);
  row('laser').tell('click');
  expect(pointing).toBe(false);
  // Home lies under the sheet, so the sheet is gone before it opens.
  controls.open({ section: 'canvas' });
  row('home').tell('click');
  expect([did.at(-1), controls.isOpen, document.activeElement]).toEqual([['home', false], false, words]);
  // The switcher is a row only when there is somewhere to go, and it too opens after the sheet has gone.
  controls.open({ section: 'canvas' });
  expect(row('switcher').hidden).toBe(true);
  places = 2;
  controls.refresh();
  expect([row('switcher').hidden, row('switcher').children.map(text => text.textContent)]).toEqual([false, ['Switcher', 'Where you can go from here · Alt+Down or say "switcher"']]);
  row('switcher').tell('click');
  expect([did.at(-1), controls.isOpen]).toEqual([['switcher', false], false]);
});

test('Permissions is a folded part above Runtime, whose line says how it stands, and Tab goes through what is open in it', async () => {
  const { permissions } = await import('./permissions.js');
  await import('./runtime.js');
  controls.section(permissions.section);
  const policy = more => permissions.hear({ type: 'permissions', kinds: [{ kind: 'paint', title: 'Paint on this canvas', level: 'ask', levels: ['ask', 'allow', 'deny'] }], remembered: [], damaged: null, ...more }, () => true);
  policy({ remembered: [{ operation: 'open', resource: 'a', allow: true, text: 'open "Budget"' }, { operation: 'open', resource: 'b', allow: false, text: 'open "Form"' }] });
  controls.open();
  const mine = part('permissions');
  // Folded like every other part: one row, and its line.
  expect([mine.head.getAttribute('aria-expanded'), mine.body.hidden, mine.line.textContent]).toEqual(['false', true, 'asks first · 2 remembered']);
  expect(scroller.children.indexOf(mine.element)).toBeLessThan(scroller.children.indexOf(part('runtime').element));
  // What the server says next is in the line at once, also while the part is folded.
  policy({ kinds: [{ kind: 'paint', title: 'Paint on this canvas', level: 'allow', levels: ['ask', 'allow', 'deny'] }] });
  expect(mine.line.textContent).toBe('allows everything');
  controls.open({ section: 'permissions', focus: true });
  expect([mine.head.getAttribute('aria-expanded'), mine.body.hidden, document.activeElement]).toEqual(['true', false, mine.head]);
  // Tab goes from the row of the part into what it shows, and stays in the sheet.
  expect(key({ key: 'Tab' })).toBe(true);
  expect([mine.body.contains(document.activeElement), document.activeElement.textContent]).toEqual([true, 'Allow']);
  controls.close();
});

test('the line of Runtime names the model that answers now, and not the one the run began with', async () => {
  await import('./runtime.js');
  const { models } = await import('./models.js');
  const began = more => controls.hear(settings({ values: { ...settings().values, assistant: '/bin/assistant', model: 'provider/luna', ...more } }));
  // Until the assistant has said what it runs, the line has what the run was started with.
  models.hear({ type: 'models', now: null });
  began();
  controls.open();
  const line = () => part('runtime').line.textContent;
  expect(line()).toBe('provider/luna \u00b7 low \u00b7 no voice \u00b7 port 8790');
  // After a change, by a click or by voice, the settings still say Luna: that is for the next start.
  models.hear({ type: 'models', now: { entry: 'sol', name: 'Sol', serving: 'standard', effort: 'high' } });
  controls.refresh();
  expect(line()).toBe('Sol \u00b7 high thinking \u00b7 no voice \u00b7 port 8790');
  began({ assistant: null });
  expect(line()).toBe('no assistant \u00b7 no voice \u00b7 port 8790');
  models.hear({ type: 'models', now: null });
  controls.close();
});
