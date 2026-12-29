// What the section about the assistant's session says under its switches.
import { expect, test } from 'bun:test';

globalThis.document ??= { getElementById: () => null };
const { describe, status, LIVE_VOICE } = await import('./session-context.js');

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
