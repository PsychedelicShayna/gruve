// What the section about the assistant's session says under its switches.
import { expect, test } from 'bun:test';

globalThis.document ??= { getElementById: () => null };
const { describe, status, merged, drafting, LIVE_VOICE } = await import('./session-context.js');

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
  draft.settled(false);
  // The area has lost the focus by then, and the sheet may be opened anew.
  expect(draft.news('Use blue.', 'Far too long.')).toBe(null);
  expect(draft.news('Use blue.', 'Far too long.')).toBe(null);
  // Leaving it again tries once more, and a save that worked is the new ground.
  expect(draft.commit('Shorter.')).toBe('Shorter.');
  draft.settled(true);
  expect(draft.news('Shorter.', 'Shorter.')).toBe('Shorter.');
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
  draft.settled(true);
  expect(draft.news('A', 'A')).toBe('A');
});
