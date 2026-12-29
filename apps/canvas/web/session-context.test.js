// What the section about the assistant's session says under its switches.
import { expect, test } from 'bun:test';

globalThis.document ??= { getElementById: () => null };
// All test files of a run share one sheet, and in no fixed order. The part that the module adds to it when it loads is
// for the page: left in, it would stand in the sheet that the tests of the sheet open after this file.
const { controls } = await import('./controls.js');
const section = controls.section;
controls.section = () => {};
const { describe, status, merged, drafting, summary, LIVE_VOICE } = await import('./session-context.js');
controls.section = section;

const session = { id: '01a0c2d4-9e5a-74e1-8f4b', file: '/sessions/a.jsonl', usage: { tokens: 82000, window: 200000, percent: 41.2 } };

test('each switch says what the assistant would be told', () => {
  expect(describe('tell_session', session)).toBe('01a0c2d4-9e5a\u2026');
  expect(describe('tell_session', { id: 'short' })).toBe('short');
  expect(describe('tell_context', session)).toBe('41 % of 200k tokens');
  expect(describe('tell_context', { usage: { tokens: null, window: 900, percent: null } })).toBe('900 tokens, and how full is not known now');
  expect(describe('tell_transcript', session)).toBe('/sessions/a.jsonl');
  expect(describe('tell_history', session)).toContain('kept in memory only');
});

test('what is not known says so, and why when there is no assistant', () => {
  for (const key of ['tell_session', 'tell_context']) {
    expect(describe(key, null)).toBe('Not known yet.');
    expect(describe(key, {}, { assistant: '/bin/npi' })).toBe('Not known yet.');
    expect(describe(key, null, { assistant: null })).toBe('No assistant is running.');
  }
  expect(describe('tell_transcript', { id: 'a' })).toBe('No transcript is written.');
  expect(describe('tell_transcript', null)).toBe('No transcript is written.');
});

test('keeping the session never hides that live calls are transcribed', () => {
  const live = 'NeoPi transcribes live calls either way, in a private temporary file.';
  expect(describe('keep_session', null, { keep_session: false }, { saves: true })).toBe(`Nothing of what is said is written down. ${live}`);
  expect(describe('keep_session', null, { keep_session: true }, { saves: true })).toBe(`NeoPi writes a transcript into the folder sessions beside the canvas. ${live}`);
  expect(describe('keep_session', null, { keep_session: false }, { saves: false })).toBe(`Nothing is saved in this run. ${live}`);
  // Nothing promises that the voice of a call follows the instructions.
  expect(LIVE_VOICE).toContain('may not follow these');
});

test('the line under the instructions says what became of them', () => {
  expect(status({ saves: true, saved: false, problem: '' })).toBe('');
  expect(status({ saves: true, saved: true, problem: '' })).toBe('Saved. The assistant hears of it with your next words.');
  expect(status({ saves: false, saved: false, problem: '' })).toBe('Kept for this run only: nothing is saved.');
  expect(status({ saves: false, saved: true, problem: '' })).toContain('Kept for this run only.');
  expect(status({ saves: true, saved: true, problem: 'Too long.' })).toBe('Too long.');
});

test('news of the saved text shows at once in an area that has nothing unsaved', () => {
  const draft = drafting();
  expect(draft.news('Use blue.', '')).toBe('Use blue.');
  expect(draft.news('Use blue.\nUse green.', 'Use blue.')).toBe('Use blue.\nUse green.');
  expect(draft.commit('Use blue.\nUse green.')).toBe(null);
});

test('what was typed stays when its save is refused, whatever news comes after', () => {
  const draft = drafting();
  draft.news('Use blue.', '');
  expect(draft.commit('Far too long.')).toBe('Far too long.');
  expect(draft.settled('Far too long.', false, 'Far too long.')).toBe(null);
  // The area has lost the focus by then, and the sheet may be opened anew.
  expect(draft.news('Use blue.', 'Far too long.')).toBe(null);
  expect(draft.news('Use blue.', 'Far too long.')).toBe(null);
  // Leaving it again tries once more, and a save that worked is the new ground.
  expect(draft.commit('Shorter.')).toBe('Shorter.');
  draft.settled('Shorter.', true, 'Shorter.');
  expect(draft.news('Shorter\nVoice.', 'Shorter.')).toBe('Shorter\nVoice.');
  expect(draft.news('Shorter.', 'Shorter\nVoice.')).toBe('Shorter.');
  expect(draft.commit('Shorter.')).toBe(null);
});

test('saving what was typed keeps a line that was remembered or forgotten meanwhile', () => {
  expect(merged('A', 'A\nmine', 'A')).toBe('A\nmine');
  expect(merged('A', 'A\nmine', 'A\nvoice')).toBe('A\nmine\nvoice');
  expect(merged('A\nB', 'A\nB\nmine', 'A')).toBe('A\nmine');
  expect(merged('A', 'A changed', 'A\nvoice')).toBe('A changed\nvoice');
  expect(merged('', 'mine', 'mine')).toBe('mine');
  const draft = drafting();
  draft.news('A', '');
  // While "A and mine" is typed, a line is remembered by voice. The area keeps the typing.
  expect(draft.news('A\nvoice', 'A\nmine')).toBe(null);
  expect(draft.commit('A\nmine')).toBe('A\nmine\nvoice');
});

test('a correction while a save is on its way is saved too, also back to what was there', () => {
  const draft = drafting();
  draft.news('A', '');
  expect(draft.commit('B')).toBe('B');
  // The same once more asks nothing, and news of that very save changes nothing in the area.
  expect(draft.commit('B')).toBe(null);
  expect(draft.news('B', 'A')).toBe(null);
  expect(draft.commit('A')).toBe('A');
  draft.settled('B', true, 'A');
  draft.settled('A', true, 'A');
  expect(draft.news('A\nvoice', 'A')).toBe('A\nvoice');
});

test('a correction while a save is on its way keeps what was remembered or forgotten meanwhile', () => {
  const draft = drafting();
  draft.news('A', '');
  expect(draft.commit('A\nB')).toBe('A\nB');
  // Before any news of that save, a correction loses nothing of its own.
  expect(draft.commit('A\nB\nC')).toBe('A\nB\nC');
  draft.settled('A\nB', true, 'A\nB\nC');
  draft.settled('A\nB\nC', true, 'A\nB\nC');
  expect(draft.commit('B')).toBe('B');
  // The save has arrived and a line was remembered after it. The correction drops its own line and keeps that one.
  expect(draft.news('B\nvoice', 'B')).toBe(null);
  expect(draft.commit('C')).toBe('C\nvoice');
  // A line that was forgotten meanwhile stays forgotten, and one the earlier save removed can be typed again.
  const other = drafting();
  other.news('x\ny', '');
  expect(other.commit('y\nz')).toBe('y\nz');
  expect(other.news('z', 'y\nz')).toBe(null);
  expect(other.commit('x\ny\nq')).toBe('x\nq');
});

test('a save that worked is the ground for later typing, also when a correction of it is refused', () => {
  const draft = drafting();
  draft.news('A', '');
  expect(draft.commit('B')).toBe('B');
  expect(draft.commit('Far too long.')).toBe('Far too long.');
  expect(draft.news('B', 'Far too long.')).toBe(null);
  expect(draft.settled('B', true, 'Far too long.')).toBe(null);
  expect(draft.settled('Far too long.', false, 'Far too long.')).toBe(null);
  expect(draft.commit('D')).toBe('D');
  // And back to what is saved asks nothing.
  draft.settled('D', false, 'D');
  expect(draft.commit('B')).toBe(null);
});

test('a line that was just begun is not taken away by news, and what is saved meanwhile shows after the answer', () => {
  const draft = drafting();
  draft.news('A', '');
  expect(draft.news('A', 'A\n')).toBe(null);
  expect(draft.news('A\nvoice', 'A\n')).toBe('A\nvoice\n');
  expect(draft.commit('A\nvoice\nmine')).toBe('A\nvoice\nmine');
  expect(draft.news('A\nvoice\nmine\nmore', 'A\nvoice\nmine')).toBe(null);
  expect(draft.settled('A\nvoice\nmine', true, 'A\nvoice\nmine')).toBe('A\nvoice\nmine\nmore');
});

test('a line that a merged save brought into the area stays forgotten or taken out when that save was refused', () => {
  const draft = drafting();
  draft.news('A', '');
  expect(draft.news('A\nvoice', 'A\nmine')).toBe(null);
  expect(draft.commit('A\nmine')).toBe('A\nmine\nvoice');
  draft.settled('A\nmine\nvoice', false, 'A\nmine\nvoice');
  // It is forgotten by voice, and the typing is corrected: the line does not come back.
  expect(draft.news('A', 'A\nmine\nvoice')).toBe(null);
  expect(draft.commit('A\nbetter\nvoice')).toBe('A\nbetter');
  // The same when the news comes before the answer of the first save.
  const early = drafting();
  early.news('A', '');
  early.news('A\nvoice', 'A\nmine');
  expect(early.commit('A\nmine')).toBe('A\nmine\nvoice');
  early.news('A', 'A\nmine\nvoice');
  expect(early.commit('A\nbetter\nvoice')).toBe('A\nbetter');
  // Taking the line out of the area after a refusal makes the text shorter: it is not put in again.
  const long = drafting();
  long.news('A', '');
  long.news('A\nvoice', 'A\nmine');
  expect(long.commit('A\nmine')).toBe('A\nmine\nvoice');
  long.settled('A\nmine\nvoice', false, 'A\nmine\nvoice');
  expect(long.commit('A\nmine')).toBe('A\nmine');
});

test('the folded part says how many lines stand and what the assistant may learn', () => {
  const values = { instructions: 'Use blue for risks.\n\nCall the manager Sam.\nBe brief.', tell_session: true, tell_context: false, tell_transcript: false };
  expect(summary({ values })).toBe('3 standing lines \u00b7 knows its session id');
  expect(summary({ values: { ...values, instructions: 'Be brief.', tell_context: true } })).toBe('1 standing line \u00b7 knows its session id, context');
  // What is switched off is not named, and nothing is claimed before the settings are known.
  expect(summary({ values: { instructions: '', tell_session: false } })).toBe('no standing lines \u00b7 knows nothing of its session');
  expect(summary({ values: {} })).toBe('no standing lines \u00b7 knows nothing of its session');
});
