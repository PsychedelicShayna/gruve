// A source for the tests of the store: two messages, and between them everything the canvas has to drop without
// stumbling: a line far longer than it takes, text that is no JSON, bytes that are no text, a message without an id and
// an empty line. Ends with 0.
const message = (id, text) => JSON.stringify({ id, from: 'Sam', text, at: '2026-01-27T09:14:00+01:00' });
const long = JSON.stringify({ id: 'long', from: 'Sam', text: 'x'.repeat(200 * 1024) });
const lines = [message('1', 'Form'), long, 'not a line', '{"from":"Sam","text":"Budget"}', '', message('2', 'Confirm')];
const text = lines.map(line => Buffer.from(line + '\n'));
text.splice(3, 0, Buffer.from([0xff, 0xfe, 0x0a]));
process.stdout.write(Buffer.concat(text));
