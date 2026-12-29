import { expect, test } from 'bun:test';
import { mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { run, wrong } from './check.js';

const played = `${import.meta.dir}/played.js`;
const standup = `${import.meta.dir}/fixtures/standup.jsonl`;

test('the lines of a file are printed in order and the source ends with 0', async () => {
  const { lines, problems, code, errors } = await run(played, [standup]);
  expect(problems).toEqual([]);
  expect(errors).toBe('');
  expect(code).toBe(0);
  expect(lines.map(line => line.id)).toEqual(['1', '2', '3', '4', '5', '5', '2', '6', '7', '8']);
});

test('the fixture has a long message, a withdrawal, a repeated id and a message without a time', async () => {
  const { lines } = await run(played, [standup]);
  expect(lines[3].text.length).toBeGreaterThan(2000);
  expect(lines[5]).toEqual({ id: '5', gone: true });
  expect(lines.filter(line => line.id === '2').map(line => line.text)).toEqual([
    'Confirm the room for Thursday',
    'Confirm the room for Friday',
  ]);
  expect(lines[8].at).toBeUndefined();
});

test('a line is printed as it is written, also one the canvas will drop', async () => {
  const file = `${mkdtempSync(`${tmpdir()}/played-`)}/lines.jsonl`;
  const long = JSON.stringify({ id: '2', from: 'Sam', text: 'x'.repeat(70000) });
  writeFileSync(file, `{"id":"1","from":"Sam","text":"Form"}\r\n\nBudget\n${long}\n{"id":"3","from":"Sam","text":"Confirm"}`);
  const { lines, problems, code } = await run(played, [file]);
  expect(lines.map(line => line.text)).toEqual(['Form', 'Confirm']);
  expect(problems.map(problem => problem.split(':')[0])).toEqual(['not JSON', 'longer than 64 KB']);
  expect(code).toBe(0);
});

test('with a pace the lines come one after the other', async () => {
  const began = Bun.nanoseconds();
  const { stopped, lines } = await run(played, [standup, '--pace', '150'], { until: lines => lines.length >= 3 });
  expect(stopped).toBe(true);
  expect(lines.length).toBe(3);
  expect((Bun.nanoseconds() - began) / 1e6).toBeGreaterThan(250);
});

test('without a readable file, or with a pace that is no number, it says why and ends with 2', async () => {
  for (const args of [[], [`${import.meta.dir}/fixtures/none.jsonl`], [import.meta.dir], [standup, '--pace', 'slow'], [standup, '--loud']]) {
    const { lines, code, errors } = await run(played, args);
    expect(lines).toEqual([]);
    expect(code).toBe(2);
    expect(errors).toStartWith('played: ');
    expect(errors.trimEnd().split('\n').length).toBe(1);
  }
});
