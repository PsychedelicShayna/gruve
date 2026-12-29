// A stand-in source for the tests of `check.js`: two messages, a line that is none, and a withdrawal. With an argument it
// never ends.
const knows = process.env.FEED_SECRET ? 'the secret' : 'no secret';
const say = line => console.log(typeof line === 'string' ? line : JSON.stringify(line));
say({ id: '1', from: `Sam, who knows ${knows}`, text: 'Form', at: '2026-01-27T09:14:00+01:00' });
say({ id: '2', from: 'Sam', text: 'Confirm' });
say('not a line');
say({ id: '1', gone: true });
if (process.argv[2]) setInterval(() => {}, 1000);
