import { expect, test } from 'bun:test';
import { endWithInput, held } from './input.js';

const played = `${import.meta.dir}/played.js`;
const standup = `${import.meta.dir}/fixtures/standup.jsonl`;

/** Starts the played source with a pipe as its input, as the canvas does, and resolves once it has printed a line. */
async function start(args) {
  const child = Bun.spawn([process.execPath, played, standup, ...args], {
    env: { PATH: process.env.PATH ?? '' },
    stdin: 'pipe',
    stdout: 'pipe',
    stderr: 'ignore',
  });
  const reader = child.stdout.getReader();
  const { value } = await reader.read();
  expect(new TextDecoder().decode(value)).toContain('"id":"1"');
  return { child, reader };
}

/** How the program ended, or 'still running' after this many milliseconds. Not setTimeout, as in check.js. */
const within = (child, ms) => Promise.race([child.exited, Bun.sleep(ms).then(() => 'still running')]);

test('a source ends when the input that the canvas held open ends, and not before', async () => {
  // A minute between two lines: left alone, it would run for ten.
  const { child } = await start(['--pace', '60000']);
  expect(await within(child, 400)).toBe('still running');
  // What the system does to the canvas's end of the pipe when the canvas is gone, however it went.
  await child.stdin.end();
  expect(await within(child, 5000)).toBe(0);
  expect(child.signalCode).toBeNull();
});

test('a source that finishes ends by itself while its input is still held open', async () => {
  const { child, reader } = await start([]);
  // Nobody reads on, so the rest of what it prints has to be taken off the pipe.
  (async () => { while (!(await reader.read()).done); })();
  expect(await within(child, 5000)).toBe(0);
  child.stdin.end();
});

test('only a pipe or a socket is watched, and an input that cannot be asked is left alone', () => {
  const kind = (fifo, socket) => ({ isFIFO: () => fifo, isSocket: () => socket });
  expect([held(kind(true, false)), held(kind(false, true)), held(kind(false, false))]).toEqual([true, true, false]);
  const heard = [], exits = [];
  const stdin = { on: (name, then) => heard.push([name, then]), resume: () => heard.push(['resume']) };
  const exit = () => exits.push(0);
  expect(endWithInput({ stdin, stat: () => kind(false, false), exit })).toBe(false);
  expect(endWithInput({ stdin, stat: () => { throw new Error('closed'); }, exit })).toBe(false);
  expect(heard).toEqual([]);
  expect(endWithInput({ stdin, stat: () => kind(true, false), exit })).toBe(true);
  expect(heard.map(([name]) => name)).toEqual(['end', 'close', 'error', 'resume']);
  heard[0][1]();
  expect(exits).toEqual([0]);
});
