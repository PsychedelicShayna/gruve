import { expect, test } from 'bun:test';
import { chmodSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { run } from './check.js';
import { line, stamp } from './npi-session.js';

const source = `${import.meta.dir}/npi-session.js`;

/** A directory with a program `npi` that is the stand-in, to be the whole PATH of a source: the real one is not on it. */
function standIn() {
  const dir = mkdtempSync(`${tmpdir()}/npi-stand-in-`);
  writeFileSync(`${dir}/npi`, `#!/bin/sh\nexec "${process.execPath}" "${import.meta.dir}/fixtures/npi-stand-in.js" "$@"\n`);
  chmodSync(`${dir}/npi`, 0o755);
  const env = { PATH: dir, STAND_IN: dir, TZ: 'Etc/GMT-1' };
  return { env, asked: () => readFileSync(`${dir}/asked`, 'utf8').trimEnd().split('\n') };
}

test('the answers of the assistant are printed, not what the person said, with the time of this machine', async () => {
  const { env, asked } = standIn();
  const { lines, problems, code, errors } = await run(source, ['/sessions/modern.jsonl', '--once'], { env });
  expect(problems).toEqual([]);
  expect(errors).toBe('');
  expect(code).toBe(0);
  expect(lines).toEqual([
    { id: 'a2', from: 'Budget', text: 'The form lacks the totals.\n\nI can add them.', at: '2026-01-27T09:14:05+01:00' },
    { id: 'a4', from: 'Budget', text: 'Adding the tot', at: '2026-01-27T09:16:00+01:00' },
  ]);
  expect(asked()).toEqual(['sessions read --json /sessions/modern.jsonl --max-messages 200']);
});

test('it follows the session: a new answer is a new line, a changed one comes again under its id, the rest is not repeated', async () => {
  const { env, asked } = standIn();
  const { lines, problems, stopped } = await run(source, ['/sessions/modern.jsonl', '--every', '50'], {
    env,
    until: lines => lines.length >= 4,
  });
  expect(stopped).toBe(true);
  expect(problems).toEqual([]);
  expect(lines.map(line => [line.id, line.text])).toEqual([
    ['a2', 'The form lacks the totals.\n\nI can add them.'],
    ['a4', 'Adding the tot'],
    ['a4', 'Adding the totals now.'],
    ['a6', 'Done. Confirm when you have looked.'],
  ]);
  expect(asked().length).toBeGreaterThanOrEqual(2);
});

test('a read that fails while following is tried again and prints nothing twice', async () => {
  const { env } = standIn();
  const { lines, errors } = await run(source, ['/sessions/breaks.jsonl', '--every', '50'], {
    env,
    until: lines => lines.length >= 4,
  });
  expect(lines.map(line => line.id)).toEqual(['a2', 'a4', 'a4', 'a6']);
  expect(errors).toContain('the journal is being written');
});

test('an old journal without ids and times gets ids from what was said, and no time where none is known', async () => {
  const { env } = standIn();
  const once = await run(source, ['/sessions/legacy.jsonl', '--once', '--from', 'Agent'], { env });
  expect(once.problems).toEqual([]);
  expect(once.lines.map(line => [line.from, line.text, line.at])).toEqual([
    ['Agent', 'Confirm', undefined],
    ['Agent', 'Confirm', undefined],
    ['Agent', 'Budget is open', '2026-01-27T09:20:00+01:00'],
  ]);
  const ids = once.lines.map(line => line.id);
  expect(new Set(ids).size).toBe(3);
  const again = await run(source, ['/sessions/legacy.jsonl', '--once', '--from', 'Agent'], { env });
  expect(again.lines.map(line => line.id)).toEqual(ids);
});

test('an answer longer than a line may be is cut so that the canvas takes it', async () => {
  const { env } = standIn();
  const { lines, problems } = await run(source, ['/sessions/huge.jsonl', '--once'], { env });
  expect(problems).toEqual([]);
  expect(lines.length).toBe(1);
  expect(lines[0].from).toBe('assistant');
  expect(lines[0].text).toStartWith('Budget. "quoted"');
  expect(lines[0].text).toEndWith('…');
  expect(lines[0].text.length).toBeGreaterThan(5000);
});

test('a message that is too long without its text is given up, not shortened forever', () => {
  const written = line({ id: 'a', from: 'n'.repeat(70000), text: 'Budget' });
  expect(JSON.parse(written).text).toBe('…');
});

test('what cannot work as set up ends with 2 and one sentence: no session, no npi, a session that cannot be read', async () => {
  const { env } = standIn();
  const empty = mkdtempSync(`${tmpdir()}/no-npi-`);
  for (const [args, with_] of [
    [[], env],
    [['/sessions/modern.jsonl', '--every', 'often'], env],
    [['/sessions/modern.jsonl', '--once'], { PATH: empty }],
    [['/sessions/none.jsonl', '--once'], env],
  ]) {
    const { lines, code, errors } = await run(source, args, { env: with_ });
    expect(lines).toEqual([]);
    expect(code).toBe(2);
    expect(errors).toStartWith('npi-session: ');
    expect(errors.trimEnd().split('\n').length).toBe(1);
  }
});

test('a time is written as the wall time here with its offset, and left out when it is none', () => {
  expect(stamp('2026-01-27T08:14:05.250Z', -60)).toBe('2026-01-27T09:14:05+01:00');
  expect(stamp('2026-01-27T01:30:00Z', 210)).toBe('2026-01-26T22:00:00-03:30');
  expect(stamp('2026-01-27T08:14:05Z', 0)).toBe('2026-01-27T08:14:05+00:00');
  expect(stamp('not a time')).toBeUndefined();
  expect(stamp(null)).toBeUndefined();
});
