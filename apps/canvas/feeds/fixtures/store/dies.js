// A source for the tests of the store that falls over once. The first run prints a message, leaves MARK behind and
// ends with 1; the run after it finds MARK, prints another message and stays.
import { existsSync, writeFileSync } from 'node:fs';

const mark = process.argv[2];
const say = (id, text) => console.log(JSON.stringify({ id, from: 'Sam', text, at: '2026-01-27T09:14:00+01:00' }));
if (existsSync(mark)) {
  say('2', 'Confirm');
  setInterval(() => {}, 1000);
} else {
  writeFileSync(mark, '');
  say('1', 'Form');
  console.error('falling over, as the test wants');
  process.exitCode = 1;
}
