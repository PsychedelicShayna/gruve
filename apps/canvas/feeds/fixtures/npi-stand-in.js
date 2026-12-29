// A stand-in for `npi` in the tests of `npi-session.js`: it answers `npi sessions read --json SESSION --max-messages N`
// from the files beside it and never starts an agent. SESSION is the name of a fixture in `sessions/`; the first read
// gets `NAME.1.json`, the second `NAME.2.json`, and so on until the last one there is, which every later read gets.
// What it was asked is appended to `$STAND_IN/asked`, so that a test can see the exact command.
import { appendFileSync, existsSync, readFileSync } from 'node:fs';

const [, , ...asked] = process.argv;
const state = process.env.STAND_IN;
appendFileSync(`${state}/asked`, `${asked.join(' ')}\n`);
const read = readFileSync(`${state}/asked`, 'utf8').trimEnd().split('\n').length;
const name = asked[3]?.split('/').pop().replace(/\.jsonl$/, '');

const refuse = message => {
  console.error(JSON.stringify({ type: 'error', code: 'session_catalog_error', message }));
  process.exit(1);
};
if (asked.slice(0, 3).join(' ') !== 'sessions read --json') refuse(`the stand-in only reads sessions: ${asked.join(' ')}`);
if (name === 'huge') {
  // A message that alone is longer than a line may be, with every kind of character that grows when it is written.
  const text = `Budget. ${'"quoted" \u0001 よろしく 👩‍👩‍👧 '.repeat(9000)}`;
  console.log(JSON.stringify({ version: 1, session: { title: null }, messages: [{ role: 'assistant', text, entryId: 'h1', timestamp: null }] }));
  process.exit(0);
}
if (name === 'breaks' && read === 2) refuse('the journal is being written');
const file = number => `${import.meta.dir}/sessions/${name === 'breaks' ? 'modern' : name}.${number}.json`;
let number = name === 'breaks' ? Math.max(1, read - 1) : read;
while (number > 1 && !existsSync(file(number))) number -= 1;
if (!existsSync(file(number))) refuse(`Not a readable session file: ${asked[3]}`);
process.stdout.write(readFileSync(file(number)));
