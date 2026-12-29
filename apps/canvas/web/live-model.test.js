// What the Voice part says about the two models of a conversation, with stand-ins for the sheet and the page.
import { afterAll, expect, test } from 'bun:test';
import { liveModel, told } from './live-model.js';
import { voiceControls } from './voice-controls.js';

const page = globalThis.document;
const element = tag => ({ tag, children: [], heard: {}, textContent: '', append(...more) { this.children.push(...more); }, addEventListener(what, act) { this.heard[what] = act; } });
globalThis.document = { createElement: element };
const nobody = { settings: null, action: () => ({ refresh() {} }), section() {} };
let shared = false;
afterAll(() => {
  globalThis.document = page;
  // Other tests share the Voice part, and theirs has no such rows.
  if (shared) voiceControls.start({ controls: nobody, worker: null });
});

test('both models are named, with a conversation and without one', () => {
  expect(told({ works: 'Luna · low thinking', phase: 'off' }).line).toBe('Works: Luna · low thinking. Speaks in a conversation: the live voice.');
  expect(told({ works: 'Luna · low thinking', phase: 'live' }).line).toBe('Works: Luna · low thinking. Speaks: the live voice.');
  expect(told({ works: 'Sol, fast · max thinking', phase: 'ringing' }).line).toBe('Works: Sol, fast · max thinking. Speaks: the live voice.');
  // A conversation that is over is none.
  expect(told({ works: 'Luna · low thinking', phase: 'ended' }).line).toContain('Speaks in a conversation');
  // Before the assistant has said what it runs, nothing is made up.
  expect(told({ phase: 'live' }).line).toBe('Works: the assistant’s model, which it has not named yet. Speaks: the live voice.');
});

test('it says in plain words that the live voice cannot be changed, and where the other one can', () => {
  const open = told({ works: 'Luna · low thinking', phase: 'live' }).note, closed = told({ works: 'Luna · low thinking' }).note;
  expect(open).toContain('cannot be changed during a conversation');
  expect(open).toContain('say only "use" and its name');
  expect(open).toContain('The conversation stays open');
  expect(closed).toContain('The canvas does not choose it');
  // Without an assistant nobody speaks, and what is chosen is for the next start, also when one ran and has stopped.
  const next = { line: 'Works at the next start: Sol · low thinking.', detail: 'Sol · low thinking', note: '' };
  expect([told({ works: 'Sol · low thinking', there: false, later: true }), told({ works: 'Sol · low thinking', phase: 'live', later: true })]).toEqual([next, next]);
  expect(told({ there: false, later: true }).line).toBe('');
  // A page that has lost the server claims nothing from what it last heard.
  expect(told({ works: 'Luna · low thinking', there: false })).toEqual({ line: '', detail: 'Open Model', note: '' });
});

test('the Voice part shows the line and one row that opens the Model part, and follows a change of the model', () => {
  let works = 'Luna · low thinking', later = false, follow = null, section = null;
  const opened = [];
  shared = true;
  const live = { state: 'off', there: true, toggle() {} }, voice = { off: false, turn() {} };
  const row = () => ({ show() {}, querySelectorAll: () => [] });
  const controls = { settings: null, open: how => opened.push(how), action: () => ({ refresh() {} }), section: given => { section = given; } };
  liveModel.start({ controls, works: () => works, later: () => later, watch: given => { follow = given; } });
  voiceControls.start({ controls, live, voice, worker: liveModel });
  const body = element('div');
  section.mount(body, { field: row });
  const [line, act, note] = body.children.slice(-3);
  expect(line.textContent).toBe('Works: Luna · low thinking. Speaks in a conversation: the live voice.');
  expect([act.tag, act.className, act.children.map(child => child.textContent)]).toEqual(['button', 'controls-act', ['Model that works', 'Luna · low thinking']]);
  // One click, and the sheet shows the Model part.
  const click = { detail: 1, timeStamp: 1000, clientX: 200, clientY: 300 };
  act.heard.click(click);
  // The click goes along, so that a second one in the same place is not taken for a choice in the Model part.
  expect(opened).toEqual([{ section: 'models', from: click }]);

  // A conversation opens, and during it the model is changed by a word or in the Model part.
  live.state = 'on';
  voiceControls.changed();
  expect(line.textContent).toBe('Works: Luna · low thinking. Speaks: the live voice.');
  expect(note.textContent).toContain('cannot be changed during a conversation');
  works = 'Sol · low thinking';
  follow();
  expect(line.textContent).toBe('Works: Sol · low thinking. Speaks: the live voice.');
  expect(act.children[1].textContent).toBe('Sol · low thinking');
  live.state = 'off';
  voiceControls.changed();
  voiceControls.rested();
  expect(line.textContent).toBe('Works: Sol · low thinking. Speaks in a conversation: the live voice.');
  // The assistant stops: what the Model part names is then the choice for its next start.
  later = true;
  follow();
  expect(line.textContent).toBe('Works at the next start: Sol · low thinking.');
});
