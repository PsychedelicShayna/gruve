// The button of the live conversation and the Voice part of the sheet, with stand-ins for all they work with.
import { beforeEach, expect, test } from 'bun:test';
import { conversation, engine, LINGERS, look, next, summary, voiceControls } from './voice-controls.js';

let actions = [], sections = [], refreshed = 0, waiting = [], turned = [];
const live = { state: 'off', there: true, toggled: 0, toggle() { this.toggled++; } };
const voice = { off: false, turn(on) { this.off = !on; turned.push(on); } };
const controls = {
  settings: { values: { voice: 'phonon' } },
  action(action) { actions.push(action); return { refresh: () => refreshed++ }; },
  section(section) { sections.push(section); },
};
voiceControls.start({ controls, live, voice, later: (act, after) => waiting.push({ act, after }) });
const become = (state, there = true) => { Object.assign(live, { state, there }); voiceControls.changed(); };

beforeEach(() => {
  become('calling');
  become('off');
  voiceControls.rested();
  [refreshed, waiting, turned, voice.off] = [0, [], [], false];
  controls.settings = { values: { voice: 'phonon' } };
});

test('the button is one of the dock, and a press of it starts or ends the conversation', () => {
  expect(actions.map(action => action.id)).toEqual(['call']);
  actions[0].run();
  expect(live.toggled).toBe(1);
  expect(sections.map(({ id, title, order }) => [id, title, order])).toEqual([['voice', 'Voice', 100]]);
});

test('each of the four states looks and reads differently', () => {
  expect(next('off', 'off')).toBe('off');
  expect(next('off', 'calling')).toBe('ringing');
  expect(next('ringing', 'on')).toBe('live');
  expect(next('live', 'off')).toBe('ended');
  // A call that nobody answered is over as well.
  expect(next('ringing', 'off')).toBe('ended');
  expect(next('ended', 'calling')).toBe('ringing');
  expect(look('off', true)).toEqual({ hidden: false, on: false, is: 'off', label: 'Talk to me', says: '' });
  expect(look('ringing', true)).toEqual({ hidden: false, on: true, is: 'ringing', label: 'Hang up', says: 'Connecting' });
  expect(look('live', true)).toEqual({ hidden: false, on: true, is: 'live', label: 'Hang up', says: 'Listening' });
  expect(look('ended', true)).toEqual({ hidden: false, on: false, is: 'ended', label: 'Talk to me', says: 'Ended' });
  // Without an assistant there is nobody to talk to, and no button.
  expect(look('off', false).hidden).toBe(true);
  // A conversation that the lost assistant ended leaves no word on the button that is gone with it.
  expect(look('ended', false)).toEqual({ hidden: true, on: false, is: 'ended', label: 'Talk to me', says: '' });
});

test('the button follows the conversation, and says for a while that it is over', () => {
  const state = () => actions[0].state().is;
  become('calling');
  expect([state(), voiceControls.phase]).toEqual(['ringing', 'ringing']);
  become('on');
  expect(state()).toBe('live');
  expect(waiting).toEqual([]);
  become('off');
  expect(state()).toBe('ended');
  expect(waiting.map(wait => wait.after)).toEqual([LINGERS]);
  expect(refreshed).toBe(3);
  waiting[0].act();
  expect(state()).toBe('off');
  expect(refreshed).toBe(4);
});

test('a new conversation is not cut short by the end of the one before', () => {
  become('on');
  become('off');
  become('calling');
  waiting[0].act();
  expect(voiceControls.phase).toBe('ringing');
  // News that changes nothing about the end, such as the assistant being there, does not make it last longer.
  become('off');
  become('off');
  expect(waiting.length).toBe(2);
  waiting[1].act();
  expect(voiceControls.phase).toBe('off');
});

test('the sheet says who reads aloud and whether somebody listens', () => {
  expect([engine({ voice: 'phonon' }), engine({ voice: 'off' }), engine({ voice: 'say --fast' }), engine(undefined)]).toEqual(['Phonon', '', 'say --fast', '']);
  expect(conversation('off', false)).toBe('There is no assistant to talk to.');
  expect(conversation('live', true)).toContain('microphone is open');
  expect(summary({ reader: 'Phonon', aloud: true, phase: 'off' })).toBe('Read aloud by Phonon · no conversation');
  expect(summary({ reader: 'Phonon', aloud: false, phase: 'live' })).toBe('Reading aloud is off · conversation open');
  expect(summary({ reader: '', aloud: true, phase: 'ended' })).toBe('Answers are only written · conversation ended');
});

test('the folded part tells the same from what is the case now', () => {
  const [section] = sections;
  expect(section.summary()).toBe('Read aloud by Phonon · no conversation');
  // A word or another part of the page switches reading aloud, and the button and the sheet are asked again.
  voice.turn(false);
  expect([turned, refreshed]).toEqual([[false], 1]);
  controls.settings = { values: { voice: 'off' } };
  become('on');
  expect(section.summary()).toBe('Answers are only written · conversation open');
});

test('a sheet that is opened before the server has spoken offers nothing that cannot be done', () => {
  const [section] = sections, before = globalThis.document;
  const row = () => { const buttons = [{ disabled: false }]; return { buttons, show() {}, querySelectorAll: () => buttons }; };
  const rows = [];
  globalThis.document = { createElement: () => ({}) };
  controls.settings = null;
  live.there = false;
  try {
    const update = section.mount({ append() {} }, { field: () => rows[rows.push(row()) - 1] });
    // Nobody asks the part to draw itself while there are no settings, so it has done so by itself.
    expect(rows.map(made => made.buttons[0].disabled)).toEqual([true, false, true]);
    // With an engine and an assistant, both can be pressed.
    controls.settings = { values: { voice: 'phonon' } };
    live.there = true;
    update();
    expect(rows.map(made => made.buttons[0].disabled)).toEqual([false, false, false]);
  } finally {
    globalThis.document = before;
    voiceControls.changed();
  }
});

test('the row for the numbers stands in the Voice part, after what is about the voice, and is drawn with it', () => {
  const [section] = sections, before = globalThis.document;
  const made = [], row = label => ({ label, show() {}, querySelectorAll: () => [] });
  let drawn = 0;
  const counted = { mount(body, { field }) { body.append(field({ label: 'Numbers while speaking' })); return () => drawn++; } };
  globalThis.document = { createElement: () => ({ label: 'note' }) };
  try {
    voiceControls.start({ numbers: counted });
    const update = sections.at(-1).mount({ append: (...rows) => made.push(...rows.map(one => one.label)) }, { field: ({ label }) => row(label) });
    expect(made).toEqual(['Read answers aloud', 'Read by', 'note', 'Live conversation', 'note', 'Numbers while speaking']);
    const once = drawn;
    update();
    expect(drawn).toBe(once + 1);
    expect(section.id).toBe('voice');
  } finally {
    globalThis.document = before;
  }
});
