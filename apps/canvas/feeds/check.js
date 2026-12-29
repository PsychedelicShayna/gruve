// What the tests of the sources share: whether a line is one of the protocol, and running a source to see what it
// prints. A source itself stays a single file that needs nothing but bun; this file is only for proving them.

export const LONGEST_LINE = 64 * 1024;
export const LONGEST_ID = 200;

const TIME = /^\d{4}-\d\d-\d\dT\d\d:\d\d(:\d\d(\.\d+)?)?(Z|[+-]\d\d:\d\d)$/;

/** Why the canvas would not take this line, or null if it is a message or a withdrawal. */
export function wrong(line) {
  if (new TextEncoder().encode(line).length > LONGEST_LINE) return 'longer than 64 KB';
  let message;
  try {
    message = JSON.parse(line);
  } catch {
    return 'not JSON';
  }
  if (message === null || typeof message !== 'object' || Array.isArray(message)) return 'not an object';
  if (typeof message.id !== 'string' || !message.id) return 'no id';
  if (new TextEncoder().encode(message.id).length > LONGEST_ID) return 'an id longer than 200 bytes';
  if (message.gone === true) return null;
  for (const field of ['from', 'text']) if (typeof message[field] !== 'string') return `no ${field}`;
  if (message.at !== undefined && !TIME.test(message.at)) return 'a time that is not written like 2026-01-27T09:14:00+01:00';
  return null;
}

/**
 * Runs a source and returns what it printed: `lines` (decoded), `problems` (lines the canvas would drop), `code` (how it
 * ended) and `errors` (what it wrote for a person). It gets no environment but PATH and what `env` gives, so no token of
 * this machine can reach it. A source that never ends is stopped as soon as `until(lines)` holds, or after `timeout` ms.
 */
export async function run(file, args = [], { env = {}, until = null, timeout = 5000 } = {}) {
  const child = Bun.spawn([process.execPath, file, ...args], {
    env: { PATH: process.env.PATH ?? '', ...env },
    stdin: 'ignore',
    stdout: 'pipe',
    stderr: 'pipe',
  });
  const errors = new Response(child.stderr).text();
  // Not setTimeout: the tests of the page run in the same process and put their own clock in its place.
  let ended = false;
  Bun.sleep(timeout).then(() => ended || child.kill());
  const lines = [], problems = [];
  const take = text => {
    const problem = wrong(text);
    if (problem) problems.push(`${problem}: ${text.slice(0, 80)}`);
    else lines.push(JSON.parse(text));
  };
  const decoder = new TextDecoder();
  let rest = '', stopped = false;
  for await (const chunk of child.stdout) {
    rest += decoder.decode(chunk, { stream: true });
    for (let end = rest.indexOf('\n'); end >= 0; end = rest.indexOf('\n')) {
      take(rest.slice(0, end));
      rest = rest.slice(end + 1);
    }
    if (until?.(lines)) {
      stopped = true;
      child.kill();
      break;
    }
  }
  // What a stopped source was still writing is no line.
  if (rest && !stopped) take(rest);
  const code = await child.exited;
  ended = true;
  return { lines, problems, code, errors: await errors, stopped };
}
