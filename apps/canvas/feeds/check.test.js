import { expect, test } from 'bun:test';
import { run, wrong } from './check.js';

const three = `${import.meta.dir}/fixtures/three.js`;

test('a message, a message without a time and a withdrawal are lines of the protocol', () => {
  for (const line of [
    '{"id":"1","from":"Sam","text":"Budget by Friday","at":"2026-01-27T09:14:00+01:00"}',
    '{"id":"2","from":"Sam","text":""}',
    '{"id":"1","gone":true}',
  ]) expect(wrong(line)).toBe(null);
});

test('anything else is named for what it lacks', () => {
  expect(wrong('Budget')).toBe('not JSON');
  expect(wrong('[]')).toBe('not an object');
  expect(wrong('{"from":"Sam","text":"x"}')).toBe('no id');
  expect(wrong(JSON.stringify({ id: 'x'.repeat(201), from: 'Sam', text: 'x' }))).toBe('an id longer than 200 bytes');
  expect(wrong('{"id":"1","text":"x"}')).toBe('no from');
  expect(wrong('{"id":"1","from":"Sam","text":"x","at":"Tuesday"}')).toContain('a time');
  expect(wrong(JSON.stringify({ id: '1', from: 'Sam', text: 'x'.repeat(70000) }))).toBe('longer than 64 KB');
});

test('a source that ends is read to its end', async () => {
  const { lines, problems, code } = await run(three);
  expect(lines.map(line => line.text ?? 'gone')).toEqual(['Form', 'Confirm', 'gone']);
  expect(problems).toEqual(['not JSON: not a line']);
  expect(code).toBe(0);
});

test('a source that goes on is stopped when enough was seen, and gets nothing of the environment', async () => {
  process.env.FEED_SECRET = 'kept away';
  const { lines, stopped } = await run(three, ['forever'], { until: lines => lines.length >= 2 });
  expect(stopped).toBe(true);
  expect(lines[0].from).toBe('Sam, who knows no secret');
});
