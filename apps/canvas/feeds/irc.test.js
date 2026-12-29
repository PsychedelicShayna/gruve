import { afterEach, expect, test } from 'bun:test';
import { run } from './check.js';

// The IRC server here is a stand-in on a free local port; no test names another host.

const source = `${import.meta.dir}/irc.js`;

// Not setTimeout: the page tests run in the same process and put a pretended clock in its place.
const later = (ms, act) => Bun.sleep(ms).then(act);

let standIn;
afterEach(() => standIn?.stop(true));

/**
 * A server that calls `react(line, send, socket)` for every line a client sends. `send` writes one line to that client.
 * `heard` is everything the clients said.
 */
function server(react) {
  const heard = [];
  const rest = new Map();
  standIn = Bun.listen({
    hostname: '127.0.0.1',
    port: 0,
    socket: {
      open(socket) {
        rest.set(socket, '');
      },
      data(socket, chunk) {
        const lines = (rest.get(socket) + chunk.toString()).split('\r\n');
        rest.set(socket, lines.pop());
        for (const line of lines) {
          heard.push(line);
          react(line, text => socket.write(`${text}\r\n`), socket);
        }
      },
      close(socket) {
        rest.delete(socket);
      },
      error() {},
    },
  });
  return { heard, address: `127.0.0.1:${standIn.port}` };
}

/** Welcomes whoever registers, lets them join, and then says `after(send)`. */
const welcoming = after => (line, send, socket) => {
  if (line.startsWith('USER ')) send(':stand.in 001 canvas :Welcome');
  if (line.startsWith('JOIN ')) {
    send(`:canvas!c@stand.in JOIN ${line.slice(5)}`);
    after?.(send, socket);
  }
};

test('it registers, joins after the welcome, and prints what is said in the channel', async () => {
  const { heard, address } = server(
    welcoming((send, socket) => {
      send(':sam!s@stand.in PRIVMSG #team :Budget by Friday');
      send(':kim!k@stand.in PRIVMSG canvas :only for the nick');
      send(':kim!k@stand.in PRIVMSG #other :another channel');
      send(':kim!k@stand.in NOTICE #team :a notice');
      send(':kim!k@stand.in PRIVMSG #Team :Confirm the form: today');
      // A line that arrives in two pieces is still one line.
      socket.write(':sam!s@stand.in PRIVMSG #team :For');
      socket.flush();
      later(30, () => socket.write('m\r\n'));
    }),
  );
  const { lines, problems } = await run(source, [address, 'canvas', '#team'], { until: lines => lines.length >= 3 });
  expect(problems).toEqual([]);
  expect(lines.map(line => [line.from, line.text])).toEqual([
    ['sam', 'Budget by Friday'],
    ['kim', 'Confirm the form: today'],
    ['sam', 'Form'],
  ]);
  expect(new Set(lines.map(line => line.id)).size).toBe(3);
  for (const line of lines) expect(line.at).toMatch(/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d[+-]\d\d:\d\d$/);
  expect(heard.slice(0, 3)).toEqual(['NICK canvas', 'USER canvas 0 * :canvas', 'JOIN #team']);
  // It listens and never speaks.
  expect(heard.filter(line => /^(PRIVMSG|NOTICE) /.test(line))).toEqual([]);
});

test('a channel named without its sign gets one', async () => {
  const { heard, address } = server(welcoming(send => send(':sam!s@stand.in PRIVMSG #team :Form')));
  const { lines } = await run(source, [address, 'canvas', 'team'], { until: lines => lines.length >= 1 });
  expect(lines.map(line => line.text)).toEqual(['Form']);
  expect(heard).toContain('JOIN #team');
});

test('a PING is answered with its own word, before the welcome and after', async () => {
  let pongs = 0;
  const { heard, address } = server((line, send) => {
    if (line.startsWith('USER ')) send('PING :first');
    if (line === 'PONG :first') send(':stand.in 001 canvas :Welcome');
    if (line.startsWith('JOIN ')) send('PING second');
    if (line === 'PONG :second' && !pongs++) send(':sam!s@stand.in PRIVMSG #team :Confirm');
  });
  const { lines } = await run(source, [address, 'canvas', '#team'], { until: lines => lines.length >= 1 });
  expect(lines.map(line => line.text)).toEqual(['Confirm']);
  expect(heard).toEqual(['NICK canvas', 'USER canvas 0 * :canvas', 'PONG :first', 'JOIN #team', 'PONG :second']);
});

test('colours and other marks are taken out, an action reads as one, other requests are left out', async () => {
  const { address } = server(
    welcoming(send => {
      send(':sam!s@stand.in PRIVMSG #team :\x02Budget\x02 \x0304,01by\x03 \x1fFriday\x0f');
      send(':sam!s@stand.in PRIVMSG #team :\x01ACTION confirms the form\x01');
      send(':sam!s@stand.in PRIVMSG #team :\x01VERSION\x01');
      send('@time=2026-01-27T09:14:00.000Z;msgid=abc :sam!s@stand.in PRIVMSG #team :Form');
    }),
  );
  const { lines, problems } = await run(source, [address, 'canvas', '#team'], { until: lines => lines.length >= 3 });
  expect(problems).toEqual([]);
  expect(lines.map(line => line.text)).toEqual(['Budget by Friday', '* confirms the form', 'Form']);
});

test('an endless line is dropped and what follows it still arrives', async () => {
  const { address } = server(
    welcoming((send, socket) => {
      socket.write(`:sam!s@stand.in PRIVMSG #team :${'x'.repeat(100000)}`);
      socket.flush();
      later(50, () => {
        send(' and its end');
        send(':sam!s@stand.in PRIVMSG #team :Confirm');
      });
    }),
  );
  const { lines, problems } = await run(source, [address, 'canvas', '#team'], { until: lines => lines.length >= 1 });
  expect(problems).toEqual([]);
  expect(lines.map(line => line.text)).toEqual(['Confirm']);
});

test('a nick in use ends with 1 and a sentence: after a dropped connection the old one still holds it', async () => {
  const { heard, address } = server((line, send) => {
    if (line.startsWith('USER ')) send(':stand.in 433 * canvas :Nickname is already in use');
  });
  const { lines, code, errors } = await run(source, [address, 'canvas', '#team']);
  expect(code).toBe(1);
  expect(lines).toEqual([]);
  expect(errors).toContain('canvas');
  expect(errors).toContain('in use');
  expect(heard.some(line => line.startsWith('JOIN'))).toBe(false);
});

test('a channel that does not let it in ends with 2 and the reason of the server', async () => {
  const { address } = server((line, send) => {
    if (line.startsWith('USER ')) send(':stand.in 001 canvas :Welcome');
    if (line.startsWith('JOIN ')) send(':stand.in 473 canvas #team :Cannot join channel (+i)');
  });
  const { code, errors } = await run(source, [address, 'canvas', '#team']);
  expect(code).toBe(2);
  expect(errors).toContain('Cannot join channel');
});

test('a server that closes ends with a code that starts it again', async () => {
  const { address } = server(
    welcoming((send, socket) => {
      send(':sam!s@stand.in PRIVMSG #team :Form');
      send('ERROR :Closing link');
      socket.end();
    }),
  );
  const { lines, code, errors, stopped } = await run(source, [address, 'canvas', '#team']);
  expect(stopped).toBe(false);
  expect(lines.map(line => line.text)).toEqual(['Form']);
  expect(code).toBe(1);
  expect(errors).toContain('Closing link');
});

test('a server that is not there ends with a code that starts it again', async () => {
  const { address } = server(() => {});
  standIn.stop(true);
  const { code, errors } = await run(source, [address, 'canvas', '#team']);
  expect(code).toBe(1);
  expect(errors.trim()).not.toBe('');
});

test('arguments that cannot be meant end with 2 before anything is contacted', async () => {
  const { heard, address } = server(() => {});
  for (const args of [[], [address], [address, 'canvas'], [address, 'two words', '#team'], [`${address}:x`, 'canvas', '#team'], [address, 'canvas', '#team', 'more']]) {
    const { code, errors } = await run(source, args);
    expect(code).toBe(2);
    expect(errors).toContain('irc.js SERVER');
  }
  expect(heard).toEqual([]);
});
