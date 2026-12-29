// The settings sheet on a page that only pretends to be one.
import { beforeEach, expect, test } from 'bun:test';

let timers = [];
const listeners = {}, stored = new Map();
function element(tag = '') {
  const on = {}, classes = new Set(), attributes = new Map();
  const node = {
    tagName: tag.toUpperCase(), children: [], textContent: '', value: '', hidden: false, disabled: false, parent: null,
    classList: { add: c => classes.add(c), remove: c => classes.delete(c), contains: c => classes.has(c), toggle: (c, to) => (to ?? !classes.has(c) ? classes.add(c) : classes.delete(c)) },
    setAttribute: (name, value) => { attributes.set(name, value); if (name === 'class') value.split(' ').forEach(c => classes.add(c)); },
    getAttribute: name => attributes.get(name) ?? null,
    addEventListener: (name, act) => { (on[name] ??= []).push(act); },
    tell: (name, event = {}) => (on[name] || []).forEach(act => act({ target: node, preventDefault() {}, stopPropagation() {}, ...event })),
    append(...more) { for (const child of more) { child.parent = node; node.children.push(child); } },
    replaceChildren(...more) { node.children = []; node.append(...more); },
    insertBefore(child) { node.append(child); },
    contains: other => { for (let at = other; at; at = at.parent) if (at === node) return true; return false; },
    closest: selector => { for (let at = node; at; at = at.parent) if (selector === '[data-keeps-focus]' && at.getAttribute?.('data-keeps-focus') !== null) return at; return null; },
    querySelectorAll: () => all(node).filter(n => ['BUTTON', 'INPUT'].includes(n.tagName) && !n.disabled && n.getAttribute('tabindex') !== '-1'),
    focus() { document.activeElement = node; },
    blur() { document.activeElement = document.body; },
  };
  return node;
}
const all = node => node.children.flatMap(child => [child, ...all(child)]);
const elements = {};
const $ = id => (elements[id] ??= element('div'));
const find = (root, test) => all(root).find(test);

Object.assign(globalThis, {
  document: { getElementById: $, createElement: element, createElementNS: (_, tag) => element(tag), body: element('body'), activeElement: null, visibilityState: 'visible' },
  localStorage: { getItem: key => stored.get(key) ?? null, setItem: (key, value) => stored.set(key, value), removeItem: key => stored.delete(key) },
  addEventListener: (name, act) => { listeners[name] = act; },
  setTimeout: act => timers.push(act),
});

const { controls, note, when } = await import('./controls.js');
let sent = [], accepts = true, noticed = [];
controls.start({ send: message => accepts && Boolean(sent.push(message)), notice: text => noticed.push(text) });
const [dock, sheet] = document.body.children, [scroller] = sheet.children;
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
  [sent, accepts, noticed, timers] = [[], true, [], []];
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
  expect(scroller.children.map(section => section.getAttribute('data-section'))).toEqual(['a', 'b', 'late']);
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
