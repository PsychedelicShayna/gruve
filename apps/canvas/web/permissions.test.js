// The Permissions part of the settings on a page that only pretends to be one. The rows are the real ones of the sheet.
import { beforeEach, expect, test } from 'bun:test';

function element(tag = '') {
  const on = {}, attributes = new Map();
  const node = {
    tagName: tag.toUpperCase(), className: '', children: [], textContent: '', hidden: false, disabled: false, parent: null,
    setAttribute: (name, value) => { attributes.set(name, value); if (name === 'class') node.className = value; },
    getAttribute: name => attributes.get(name) ?? null,
    addEventListener: (name, act) => { (on[name] ??= []).push(act); },
    click: () => (on.click || []).forEach(act => act({ target: node, preventDefault() {} })),
    append(...more) { for (const child of more) { child.parent = node; node.children.push(child); } },
    replaceChildren(...more) { node.children = []; node.append(...more); },
    contains: other => { for (let at = other; at; at = at.parent) if (at === node) return true; return false; },
    focus: () => { document.activeElement = node; },
  };
  return node;
}
const all = node => node.children.flatMap(child => [child, ...all(child)]);
const stored = new Map();
// Another file's page may be there already. Only what this one needs is put in its place.
Object.assign(globalThis, {
  document: { createElement: element, createElementNS: (_, tag) => element(tag), getElementById: () => null, activeElement: null, querySelectorAll: () => [] },
  localStorage: globalThis.localStorage ?? { getItem: key => stored.get(key) ?? null, setItem: (key, value) => stored.set(key, value) },
  addEventListener: globalThis.addEventListener ?? (() => {}),
});

const { controls } = await import('./controls.js');
const { permissions } = await import('./permissions.js');

let sent = [], accepts = true;
const send = message => accepts && Boolean(sent.push(message));
const body = element('div');
permissions.mount(body, controls);

const LEVELS = ['ask', 'allow', 'deny'];
const line = (kind, title, level, levels = LEVELS) => ({ kind, title, level, levels });
const kept = (operation, resource, allow, text) => ({ operation, resource, allow, text });
const policy = (more = {}) => ({ type: 'permissions', grants: {}, kinds: [line('paint', 'Paint on this canvas', 'allow')], remembered: [], damaged: null, ...more });
const hear = more => permissions.hear(policy(more), send);
const texts = () => all(body).filter(node => !node.children.length && node.textContent && !node.parent.hidden && !node.hidden).map(node => node.textContent);
const pills = title => all(body).find(node => node.getAttribute('aria-label') === title)?.children ?? [];
const shown = title => pills(title).map(pill => `${pill.textContent}${pill.getAttribute('aria-checked') === 'true' ? '*' : ''}`);
const press = text => all(body).find(node => node.tagName === 'BUTTON' && node.textContent === text && !node.parent.hidden).click();

beforeEach(() => {
  [sent, accepts] = [[], true];
  hear();
});

test('there is a line for each kind the server names and for no other, with the levels it offers', () => {
  expect(shown('Paint on this canvas')).toEqual(['Ask', 'Allow*', 'Never']);
  expect(texts()).not.toContain('Run commands and use files');
  // A kind is not shown for being known. It is shown when the server says that a tool needs it.
  hear({ kinds: [line('paint', 'Paint on this canvas', 'ask'), line('shell', 'Run commands and use files', 'deny', ['ask', 'deny'])] });
  expect(shown('Paint on this canvas')).toEqual(['Ask*', 'Allow', 'Never']);
  // What the server does not offer cannot be chosen: all of the shell has no "allow" here.
  expect(shown('Run commands and use files')).toEqual(['Ask', 'Never*']);
  // The levels and their order are the server's, also one that the menu has no word for.
  hear({ kinds: [line('paint', 'Paint on this canvas', 'ask', ['deny', 'ask', 'once'])] });
  expect(shown('Paint on this canvas')).toEqual(['Never', 'Ask*', 'once']);
  hear({ kinds: [] });
  expect(texts()).toContain('The assistant has nothing it would need a permission for.');
  expect(pills('Paint on this canvas')).toEqual([]);
});

test('a choice asks the server, and shows only what the server says holds', () => {
  pills('Paint on this canvas')[0].click();
  expect(sent).toEqual([{ type: 'permit', do: 'grant', kind: 'paint', level: 'ask' }]);
  expect(shown('Paint on this canvas')).toEqual(['Ask', 'Allow*', 'Never']);
  hear({ kinds: [line('paint', 'Paint on this canvas', 'ask')] });
  expect(shown('Paint on this canvas')).toEqual(['Ask*', 'Allow', 'Never']);
  pills('Paint on this canvas')[2].click();
  expect(sent.at(-1)).toEqual({ type: 'permit', do: 'grant', kind: 'paint', level: 'deny' });
  // Without a connection nothing changes, and it says so.
  accepts = false;
  pills('Paint on this canvas')[1].click();
  expect(texts()).toContain('The canvas is not running.');
  // What the server says next is news from a canvas that runs.
  accepts = true;
  hear();
  expect(texts()).not.toContain('The canvas is not running.');
});

test('without a connection nothing of the last server stays to be pressed', () => {
  hear({ damaged: 'reading canvas-permissions.json: EOF', remembered: [kept('paint', '', true, 'paint on the canvas')] });
  permissions.lost();
  expect(all(body).filter(node => node.tagName === 'BUTTON' && !node.parent.hidden)).toEqual([]);
  expect(texts()).toEqual(['Waiting for the canvas.']);
  // The next server says what holds for it, and the lines are its own.
  hear();
  expect(shown('Paint on this canvas')).toEqual(['Ask', 'Allow*', 'Never']);
  expect(texts()).not.toContain('Reset permissions');
});

test('a button that is pressed with the keyboard leaves the focus at its place', () => {
  const answers = ['Budget', 'Plan', 'Notes'].map(name => kept('read_canvas', name, true, `read the canvas “${name}”`));
  const forgets = () => all(body).filter(node => node.textContent === 'Forget');
  hear({ remembered: answers });
  forgets()[1].focus();
  hear({ remembered: [answers[0], answers[2]] });
  expect(document.activeElement).toBe(forgets()[1]);
  // The last of three is gone: the one before it has the focus, and not the button that forgets all the others.
  hear({ remembered: answers });
  forgets()[2].focus();
  hear({ remembered: [answers[0], answers[1]] });
  expect(document.activeElement).toBe(forgets()[1]);
  // "Forget all" keeps the focus while it is there.
  const every = () => all(body).find(node => node.textContent === 'Forget all');
  hear({ remembered: answers });
  every().focus();
  hear({ remembered: [answers[0], answers[2]] });
  expect(document.activeElement).toBe(every());
  forgets()[1].focus();
  // The last of them is gone: the one before it has the focus, and never a button that is no longer on the page.
  hear({ remembered: [answers[0]] });
  expect(document.activeElement).toBe(forgets()[0]);
  // Reset takes its own row away. The focus goes on to what is kept.
  hear({ remembered: [answers[0]], damaged: 'EOF' });
  all(body).find(node => node.textContent === 'Reset permissions').focus();
  hear({ remembered: [answers[0]] });
  expect(document.activeElement).toBe(forgets()[0]);
  document.activeElement = null;
});

test('kept answers are plain lines that can be forgotten, one or all', () => {
  expect(texts()).toContain('No answer is remembered.');
  expect(texts()).not.toContain('Forget');
  const budget = kept('read_canvas', 'Budget', true, 'read the canvas “Budget”');
  hear({ remembered: [budget] });
  expect(texts()).toEqual(expect.arrayContaining(['always: read the canvas “Budget”', 'Forget']));
  expect(texts()).not.toContain('No answer is remembered.');
  // One answer needs no second way to forget it.
  expect(texts()).not.toContain('Forget all');
  press('Forget');
  expect(sent).toEqual([{ type: 'permit', do: 'forget', operation: 'read_canvas', resource: 'Budget' }]);
  // It stays until the server says that it is gone.
  expect(texts()).toContain('always: read the canvas “Budget”');

  hear({ remembered: [budget, kept('paint', '', false, 'paint on the canvas')] });
  expect(texts()).toEqual(expect.arrayContaining(['always: read the canvas “Budget”', 'never: paint on the canvas', 'Forget all']));
  sent = [];
  press('Forget all');
  expect(sent).toEqual([
    { type: 'permit', do: 'forget', operation: 'read_canvas', resource: 'Budget' },
    { type: 'permit', do: 'forget', operation: 'paint', resource: '' },
  ]);
  hear();
  expect(texts()).toContain('No answer is remembered.');
});

test('resetting is offered only while the server says that the file is damaged', () => {
  expect(texts()).not.toContain('Reset permissions');
  hear({ damaged: 'reading canvas-permissions.json: EOF while parsing an object' });
  expect(texts()).toContain('Reset permissions');
  expect(texts().some(text => text.includes('reading canvas-permissions.json: EOF while parsing an object'))).toBe(true);
  // What is allowed is said by the lines, which can be changed meanwhile, and not by this note.
  expect(texts().some(text => /painting|allowed and/.test(text))).toBe(false);
  press('Reset permissions');
  expect(sent).toEqual([{ type: 'permit', do: 'reset' }]);
  hear();
  expect(texts()).not.toContain('Reset permissions');
});
