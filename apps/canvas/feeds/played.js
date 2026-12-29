// played.js FILE [--pace MS]: a source that prints the lines of a file and ends.
//
// For trying the canvas and for tests: a recorded conversation arrives as if it were said now. Every line of the file
// is printed as it is written, so a file can also hold what the canvas must drop. Empty lines are left out.
// Ends with 0 after the last line (the canvas does not start it again), with 2 when it cannot run as set up.


import { endWithInput } from './input.js';

const usage = 'usage: bun played.js FILE [--pace MS]';

/** What the arguments ask for: `{file, pace}`, or `{error}` in a sentence. */
export function asked(args) {
  let file = null, pace = 0;
  for (let i = 0; i < args.length; i += 1) {
    if (args[i] === '--pace') {
      pace = Number(args[i += 1]);
      if (!Number.isFinite(pace) || pace < 0 || args[i] === '') return { error: `--pace takes milliseconds (${usage})` };
    } else if (args[i].startsWith('--') || file !== null) return { error: `${args[i]} is not understood (${usage})` };
    else file = args[i];
  }
  return file === null ? { error: `no file to play (${usage})` } : { file, pace };
}

async function main() {
  endWithInput();
  const { file, pace, error } = asked(process.argv.slice(2));
  let text;
  try {
    if (error) throw new Error(error);
    text = await Bun.file(file).text();
  } catch (problem) {
    console.error(`played: ${error ?? `${file} cannot be read (${problem.code ?? problem.message})`}`);
    process.exitCode = 2;
    return;
  }
  let first = true;
  for (const line of text.split('\n')) {
    const written = line.endsWith('\r') ? line.slice(0, -1) : line;
    if (!written.trim()) continue;
    if (pace && !first) await Bun.sleep(pace);
    first = false;
    process.stdout.write(`${written}\n`);
  }
}

if (import.meta.main) await main();
