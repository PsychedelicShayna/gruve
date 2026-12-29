import { afterEach, expect, test } from 'bun:test';
import { run } from './check.js';
import { line } from './telegram.js';

// The bot API here is a stand-in on a free local port. `run` hands the source no environment but PATH and what a test
// gives, and every test gives the stand-in's address, so nothing in this file can reach the real service.

const source = `${import.meta.dir}/telegram.js`;
const TOKEN = '1234:stand-in-token';
const group = { id: -1001, type: 'supergroup', title: 'Budget' };
const sam = { id: 7, first_name: 'Sam' };
const at = Date.UTC(2026, 0, 27, 9, 14) / 1000;

const said = (update_id, message_id, text, more = {}) => ({
  update_id,
  message: { message_id, date: at, chat: group, from: sam, text, ...more },
});

let standIn;
afterEach(() => standIn?.stop(true));

/** Answers each poll with the next of `answers` (a body, or a function giving a Response), then with nothing new. */
function api(answers) {
  const asked = [];
  let next = 0;
  standIn = Bun.serve({
    hostname: '127.0.0.1',
    port: 0,
    async fetch(request) {
      asked.push({ path: new URL(request.url).pathname, body: await request.json().catch(() => null) });
      const answer = answers[next++];
      if (typeof answer === 'function') return answer();
      if (answer) return Response.json(answer);
      await Bun.sleep(50);
      return Response.json({ ok: true, result: [] });
    },
  });
  const env = { TELEGRAM_BOT_TOKEN: TOKEN, TELEGRAM_API: `http://127.0.0.1:${standIn.port}`, TZ: 'UTC' };
  return { asked, env };
}

test('what is said in a group arrives as lines, and the next poll asks only for what is newer', async () => {
  const { asked, env } = api([
    {
      ok: true,
      result: [said(40, 1, 'Budget by Friday'), said(41, 2, 'Confirm the form', { from: { id: 8, first_name: 'Kim', last_name: 'Lee' } })],
    },
    { ok: true, result: [said(42, 3, 'Form')] },
  ]);
  const { lines, problems, errors } = await run(source, ['-1001'], { env, until: lines => lines.length >= 3 });
  expect(problems).toEqual([]);
  expect(lines).toEqual([
    { id: '-1001:1', from: 'Sam', text: 'Budget by Friday', at: '2026-01-27T09:14:00+00:00' },
    { id: '-1001:2', from: 'Kim Lee', text: 'Confirm the form', at: '2026-01-27T09:14:00+00:00' },
    { id: '-1001:3', from: 'Sam', text: 'Form', at: '2026-01-27T09:14:00+00:00' },
  ]);
  expect(asked[0].path).toBe(`/bot${TOKEN}/getUpdates`);
  expect(asked[0].body.offset).toBe(0);
  expect(asked[0].body.allowed_updates).toEqual(['message', 'edited_message']);
  expect(asked[1].body.offset).toBe(42);
  expect(errors).not.toContain(TOKEN);
});

test('the time is written as the clock of the machine shows it, with its offset', async () => {
  const { env } = api([{ ok: true, result: [said(1, 1, 'Form')] }]);
  const { lines, problems } = await run(source, ['-1001'], { env: { ...env, TZ: 'Asia/Tokyo' }, until: lines => lines.length >= 1 });
  expect(problems).toEqual([]);
  expect(lines[0].at).toBe('2026-01-27T18:14:00+09:00');
});

test('a private chat, a channel and a message without words are left out', async () => {
  const { env } = api([
    {
      ok: true,
      result: [
        { update_id: 1, message: { message_id: 1, date: at, chat: { id: 7, type: 'private' }, from: sam, text: 'only for the bot' } },
        { update_id: 2, channel_post: { message_id: 2, date: at, chat: { id: -2002, type: 'channel', title: 'News' }, text: 'a post' } },
        { update_id: 3, message: { message_id: 3, date: at, chat: { id: -2002, type: 'channel', title: 'News' }, text: 'a post' } },
        { update_id: 4, message: { message_id: 4, date: at, chat: group, from: sam, new_chat_members: [sam] } },
        { update_id: 5, message: { message_id: 5, date: at, chat: group, from: sam, sticker: {} } },
        { update_id: 6, message: { message_id: 6, date: at, chat: group, from: sam, photo: [{}], caption: 'Budget, as a picture' } },
        said(7, 7, 'Confirm'),
      ],
    },
  ]);
  const { lines, problems } = await run(source, [], { env, until: lines => lines.length >= 2 });
  expect(problems).toEqual([]);
  expect(lines.map(line => [line.id, line.text])).toEqual([
    ['-1001:6', 'Budget, as a picture'],
    ['-1001:7', 'Confirm'],
  ]);
});

test('an edit that takes the caption away withdraws the message', () => {
  const edited = { message_id: 5, date: at, chat: group, from: sam, photo: [{}] };
  expect(line({ update_id: 2, edited_message: edited }, null)).toEqual({ id: '-1001:5', gone: true });
  expect(line({ update_id: 3, message: edited }, null)).toBe(null);
});

test('an edited message is the same id again', async () => {
  const { env } = api([
    { ok: true, result: [said(1, 5, 'Budget by Friday')] },
    { ok: true, result: [{ update_id: 2, edited_message: { message_id: 5, date: at, edit_date: at + 60, chat: group, from: sam, text: 'Budget by Monday' } }] },
  ]);
  const { lines } = await run(source, [], { env, until: lines => lines.length >= 2 });
  expect(lines.map(line => [line.id, line.text])).toEqual([
    ['-1001:5', 'Budget by Friday'],
    ['-1001:5', 'Budget by Monday'],
  ]);
  expect(lines[1].at).toBe(lines[0].at);
});

test('with a group named only that group is printed; without one each sender is followed by the group', async () => {
  const other = { id: -3003, type: 'group', title: 'Form' };
  const result = [said(1, 1, 'Confirm'), { update_id: 2, message: { message_id: 1, date: at, chat: other, from: sam, text: 'Budget' } }];
  let { env } = api([{ ok: true, result }]);
  const one = await run(source, ['-3003'], { env, until: lines => lines.length >= 1 });
  expect(one.lines.map(line => [line.id, line.from, line.text])).toEqual([['-3003:1', 'Sam', 'Budget']]);
  standIn.stop(true);

  ({ env } = api([{ ok: true, result }]));
  const all = await run(source, [], { env, until: lines => lines.length >= 2 });
  expect(all.lines.map(line => [line.id, line.from])).toEqual([
    ['-1001:1', 'Sam (Budget)'],
    ['-3003:1', 'Sam (Form)'],
  ]);
  // The log tells the person which number to pass to see one group only.
  expect(all.errors).toContain('-3003');
});

test('someone who writes as the group itself is called by its name', async () => {
  const { env } = api([{ ok: true, result: [said(1, 1, 'Confirm', { from: { id: 1, first_name: 'Group' }, sender_chat: group })] }]);
  const { lines } = await run(source, ['-1001'], { env, until: lines => lines.length >= 1 });
  expect(lines[0].from).toBe('Budget');
});

test('a poll that fails is tried again, with the same offset and without the token in the log', async () => {
  const { asked, env } = api([
    { ok: true, result: [said(9, 1, 'Form')] },
    () => new Response('gateway trouble', { status: 502 }),
    () => Response.json({ ok: false, error_code: 500, description: `internal trouble at /bot${TOKEN}/getUpdates` }, { status: 500 }),
    { ok: true, result: [said(10, 2, 'Confirm')] },
  ]);
  const { lines, errors, problems } = await run(source, [], { env, until: lines => lines.length >= 2, timeout: 9000 });
  expect(problems).toEqual([]);
  expect(lines.map(line => line.text)).toEqual(['Form', 'Confirm']);
  expect(asked.slice(1, 4).map(poll => poll.body.offset)).toEqual([10, 10, 10]);
  expect(errors).toContain('trying again');
  expect(errors).not.toContain(TOKEN);
}, 10000);

test('a connection that breaks is tried again and not given up', async () => {
  // Not the stand-in above: this one hangs up on the first caller and answers the second by hand.
  let callers = 0;
  const body = JSON.stringify({ ok: true, result: [said(1, 1, 'Confirm')] });
  const broken = Bun.listen({
    hostname: '127.0.0.1',
    port: 0,
    socket: {
      open(socket) {
        if (!callers++) socket.end();
      },
      data(socket) {
        const answer = callers === 2 ? body : '{"ok":true,"result":[]}';
        socket.end(`HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: ${answer.length}\r\nconnection: close\r\n\r\n${answer}`);
      },
      error() {},
    },
  });
  try {
    const env = { TELEGRAM_BOT_TOKEN: TOKEN, TELEGRAM_API: `http://127.0.0.1:${broken.port}`, TZ: 'UTC' };
    const { lines, errors } = await run(source, [], { env, until: lines => lines.length >= 1 });
    expect(lines.map(line => line.text)).toEqual(['Confirm']);
    expect(errors).toContain('trying again');
    expect(errors).not.toContain(TOKEN);
  } finally {
    broken.stop(true);
  }
});

test('without a token it ends with 2 and one sentence, and asks nobody', async () => {
  const { asked, env } = api([]);
  const { lines, code, errors } = await run(source, [], { env: { TELEGRAM_API: env.TELEGRAM_API } });
  expect(code).toBe(2);
  expect(lines).toEqual([]);
  expect(errors.trim().split('\n')).toHaveLength(1);
  expect(errors).toContain('TELEGRAM_BOT_TOKEN');
  expect(asked).toEqual([]);
});

test('a token as an argument is refused, and not repeated', async () => {
  const { asked, env } = api([]);
  const { code, errors } = await run(source, [TOKEN], { env });
  expect(code).toBe(2);
  expect(errors).not.toContain(TOKEN);
  expect(asked).toEqual([]);
});

test('a token the API does not accept ends with 2: starting again would not mend it', async () => {
  const { asked, env } = api([() => Response.json({ ok: false, error_code: 401, description: 'Unauthorized' }, { status: 401 })]);
  const { code, errors } = await run(source, [], { env });
  expect(code).toBe(2);
  expect(asked).toHaveLength(1);
  expect(errors).toContain('token');
  expect(errors).not.toContain(TOKEN);
});

test('a bot that another program already reads ends with 2 and says so', async () => {
  const { env } = api([() => Response.json({ ok: false, error_code: 409, description: 'Conflict: terminated by other getUpdates request' }, { status: 409 })]);
  const { code, errors } = await run(source, [], { env });
  expect(code).toBe(2);
  expect(errors).toContain('another program');
});
