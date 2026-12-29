// A source for the tests of the store that finishes: two messages, then 0. Each run names its messages anew, so a second
// run would show as two more.
for (const text of ['Form', 'Confirm']) {
  console.log(JSON.stringify({ id: `${process.pid}-${text}`, from: 'Sam', text, at: '2026-01-27T09:14:00+01:00' }));
}
