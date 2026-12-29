// npi-session.js SESSION [--once] [--every MS] [--last N] [--from NAME]: the answers of one agent session as a feed.
//
// SESSION is the journal of the session the person names (the `path` of `npi sessions list --json`). It is read with
// `npi sessions read --json`, which takes no lease and changes nothing, so a session that is at work can be watched.
// Only what the assistant answered is printed: what the person said to it is hers already, and thinking and tool calls
// are not in that reading at all.
//
// It follows the session: the journal is read again every five seconds (`--every`), a new answer is a new line, an
// answer whose text changed comes again under its id, and nothing is printed twice. With `--once` it prints what is
// there and ends with 0. It ends with 2 when it cannot run as set up: no session named, no `npi`, a journal that
// cannot be read. A reading that fails later is tried again at the next turn.


import { endWithInput } from './input.js';

const LONGEST_LINE = 60 * 1024; // the canvas drops a line over 64 KB; this leaves room for the ending
const usage = 'usage: bun npi-session.js SESSION [--once] [--every MS] [--last N] [--from NAME]';

/** What the arguments ask for, or `{error}` in a sentence. */
export function asked(args) {
  const wish = { session: null, once: false, every: 5000, last: 200, from: null };
  for (let i = 0; i < args.length; i += 1) {
    const word = args[i];
    if (word === '--once') wish.once = true;
    else if (word === '--from' && args[i + 1]) wish.from = args[i += 1];
    else if (word === '--every' || word === '--last') {
      const number = Number(args[i += 1]);
      if (!Number.isInteger(number) || number < 1 || args[i] === '') return { error: `${word} takes a whole number (${usage})` };
      wish[word.slice(2)] = number;
    } else if (word.startsWith('--') || wish.session !== null) return { error: `${word} is not understood (${usage})` };
    else wish.session = word;
  }
  return wish.session === null ? { error: `no session named (${usage})` } : wish;
}

/**
 * A time as the canvas shows it: the wall time of this machine with its offset, `2026-01-27T09:14:05+01:00`. Nothing for
 * a time that is missing or none. `minutesWest` is what `Date.getTimezoneOffset` gives; a test names its own.
 */
export function stamp(timestamp, minutesWest) {
  const time = typeof timestamp === 'string' ? new Date(timestamp) : null;
  if (!time || Number.isNaN(time.getTime())) return undefined;
  const east = -(minutesWest ?? time.getTimezoneOffset());
  const two = number => String(Math.trunc(Math.abs(number))).padStart(2, '0');
  const wall = new Date(time.getTime() + east * 60000).toISOString().slice(0, 19);
  return `${wall}${east < 0 ? '-' : '+'}${two(east / 60)}:${two(east % 60)}`;
}

/** The message as one line, its text cut (and ended with "…") until the line is short enough for the canvas. */
export function line(message) {
  const bytes = text => new TextEncoder().encode(text).length;
  let written = JSON.stringify(message);
  for (let text = message.text; bytes(written) > LONGEST_LINE; ) {
    let keep = Math.floor(text.length * (LONGEST_LINE / bytes(written)) * 0.9);
    // Never half of a character that takes two places.
    if (keep > 0 && text.charCodeAt(keep - 1) >= 0xd800 && text.charCodeAt(keep - 1) <= 0xdbff) keep -= 1;
    text = text.slice(0, keep);
    written = JSON.stringify({ ...message, text: `${text}…` });
    // What is too long without any text cannot be shortened here, and the canvas drops it.
    if (!text) break;
  }
  return written;
}

/**
 * The assistant's answers of one reading as `[id, line]` pairs, oldest first. A journal of today gives every message
 * an `entryId`. An old one has none: there the id is made from the time and the text of the message, and from how often
 * that pair came before in this reading, so that it stays the same when earlier messages leave the reading.
 */
export function answers(reading, from) {
  const name = from ?? (typeof reading?.session?.title === 'string' && reading.session.title.trim()) ?? null;
  const came = new Map(), found = [];
  for (const message of Array.isArray(reading?.messages) ? reading.messages : []) {
    if (message?.role !== 'assistant' || typeof message.text !== 'string' || !message.text) continue;
    let id = typeof message.entryId === 'string' && message.entryId;
    if (!id) {
      const made = `h${Bun.hash(`${message.timestamp}\n${message.text}`).toString(36)}`;
      came.set(made, (came.get(made) ?? 0) + 1);
      id = came.get(made) > 1 ? `${made}-${came.get(made)}` : made;
    }
    const at = stamp(message.timestamp);
    found.push([id, line({ id, from: name || 'assistant', text: message.text, ...(at ? { at } : {}) })]);
  }
  return found;
}

/** One reading of the journal, or `{error, missing}`: `missing` when there is no `npi` to ask. */
async function read(session, last) {
  let child;
  try {
    child = Bun.spawn(['npi', 'sessions', 'read', '--json', session, '--max-messages', String(last)], {
      stdin: 'ignore',
      stdout: 'pipe',
      stderr: 'pipe',
      timeout: 30000,
    });
  } catch {
    return { error: 'npi was not found on PATH', missing: true };
  }
  const [out, err, code] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
  if (code !== 0) {
    const said = err.trim().split('\n').pop() ?? '';
    let message = said;
    try {
      message = JSON.parse(said).message ?? said;
    } catch {}
    return { error: String(message || `npi ended with ${code}`).slice(0, 300) };
  }
  try {
    return { reading: JSON.parse(out) };
  } catch {
    return { error: 'npi answered something that is not a session' };
  }
}

async function main() {
  endWithInput();
  const wish = asked(process.argv.slice(2));
  if (wish.error) {
    console.error(`npi-session: ${wish.error}`);
    process.exitCode = 2;
    return;
  }
  const printed = new Map(); // id -> the line as it was printed last
  let failing = false;
  for (let first = true; ; first = false) {
    const { reading, error } = await read(wish.session, wish.last);
    if (error && first) {
      console.error(`npi-session: ${error}`);
      process.exitCode = 2;
      return;
    }
    // Said once, not at every turn: the log is for a person.
    if (error && !failing) console.error(`npi-session: ${error}; trying again`);
    failing = Boolean(error);
    for (const [id, written] of error ? [] : answers(reading, wish.from)) {
      if (printed.get(id) === written) continue;
      printed.delete(id);
      printed.set(id, written);
      process.stdout.write(`${written}\n`);
    }
    // Forget the oldest: an answer that left the reading does not come back.
    for (const id of printed.keys()) {
      if (printed.size <= wish.last * 4) break;
      printed.delete(id);
    }
    if (wish.once) return;
    await Bun.sleep(wish.every);
  }
}

if (import.meta.main) await main();
