// What a viewport reports about dictated words before it sends them, with played calls and a clock that the tests turn.
import { beforeEach, expect, test } from 'bun:test';
import { early } from './early.js';

let time = 0, sent = [], online = true, now = { pointed: [], view: ['s'] };
early.start({
  send: message => { if (online) sent.push(JSON.parse(JSON.stringify(message))); return online; },
  now: () => now,
  clock: () => time,
});

/** The fuse of `talk.js`, as long as it would be for these words. */
const fuse = text => 500 + Math.min(text.split(/\s+/).length * 60, 900);
const arm = text => early.armed(text, fuse(text));
/** The words go out as they stand, as one message. */
const send = text => early.sending([{ text, ...now }]);
const only = is => sent.filter(message => message.is === is);

beforeEach(() => {
  // A new connection, as `app.js` begins it.
  early.hear({});
  [sent, online, now] = [[], true, { pointed: [], view: ['s'] }];
  early.hear({ type: 'early', mode: 'ready' });
  time += 10000;
});

test('words that begin to wait are reported with what they are about, and sent with their stamp', () => {
  now = { pointed: [{ surface: 's', id: 'a' }], view: ['s', 't'] };
  arm('Draw a chart');
  const { request } = sent[0];
  expect(sent).toEqual([{ type: 'early', is: 'armed', request, revision: 1, text: 'Draw a chart', pointed: [{ surface: 's', id: 'a' }], view: ['s', 't'] }]);
  time += fuse('Draw a chart');
  expect(send('Draw a chart')).toEqual({ early: { request, revision: 1 } });
  expect(sent[1]).toEqual({ type: 'early', is: 'timings', request, bursts: [{ words: 3, gap: 0 }], fuse: 680, stopped: [], continued: 0 });
  expect(sent).toHaveLength(2);
});

test('the next burst is a new revision of the same request', () => {
  arm('Draw a chart');
  time += 400;
  early.snuffed('edit');
  arm('Draw a chart of the budget');
  expect(sent.map(({ is, revision, by }) => [is, revision, by])).toEqual([['armed', 1, undefined], ['withdrawn', 1, 'edit'], ['armed', 2, undefined]]);
  expect(new Set(sent.map(message => message.request)).size).toBe(1);
  expect(sent[2].text).toBe('Draw a chart of the budget');
  time += 900;
  expect(send('Draw a chart of the budget').early.revision).toBe(2);
  expect(only('timings')[0]).toMatchObject({ bursts: [{ words: 3, gap: 0 }, { words: 3, gap: 400 }], fuse: 860, stopped: ['edit'], continued: 1 });
});

test('whatever stops the fuse withdraws the words at once, and only once', () => {
  for (const by of ['edit', 'key', 'composition', 'tab']) {
    sent = [];
    arm('Move this there');
    const { request, revision } = sent[0];
    early.snuffed(by);
    expect(sent[1]).toEqual({ type: 'early', is: 'withdrawn', request, revision, by });
    // Nothing burns any more, so nothing more is stopped.
    early.snuffed('key');
    expect(sent).toHaveLength(2);
    // Enter sends them later: they are not the armed ones any more.
    expect(send('Move this there')).toEqual({});
    expect(only('timings')[0]).toMatchObject({ fuse: 0, stopped: [by] });
  }
});

test('a correction is no continuation, and each request has its own number', () => {
  arm('Draw a pie chart');
  time += 300;
  early.snuffed('key');
  time += 2000;
  arm('Draw a bar chart now');
  time += fuse('Draw a bar chart now');
  const first = send('Draw a bar chart now').early;
  expect(first.revision).toBe(2);
  expect(only('timings')[0]).toMatchObject({ bursts: [{ words: 4, gap: 0 }, { words: 3, gap: 2300 }], continued: 0 });
  arm('Thanks a lot');
  expect(sent.at(-1)).toMatchObject({ is: 'armed', request: first.request + 1, revision: 1 });
});

test('pointing while the words wait arms them again with what is pointed at now', () => {
  arm('Colour this red');
  time += 200;
  now = { pointed: [{ surface: 's', id: 'b' }], view: ['s'] };
  // `talk.linger()` lets the fuse begin again without stopping it.
  arm('Colour this red');
  expect(sent.map(({ is, revision, pointed }) => [is, revision, pointed.length])).toEqual([['armed', 1, 0], ['armed', 2, 1]]);
  time += 700;
  expect(send('Colour this red').early.revision).toBe(2);
  expect(only('timings')[0]).toMatchObject({ bursts: [{ words: 3, gap: 0 }], continued: 0 });
});

test('Enter sends the armed words before the fuse ends, and no key sent what burned down', () => {
  arm('Draw a chart');
  time += 100;
  expect(send('Draw a chart').early.revision).toBe(1);
  expect(only('timings')[0].fuse).toBe(0);
});

test('other words than the armed ones, or several pieces, carry no stamp', () => {
  arm('Draw a chart');
  expect(send('Draw a chart now')).toEqual({});
  arm('And a card');
  expect(early.sending([{ text: 'Draw a chart', ...now }, { text: 'And a card', ...now }])).toEqual({});
  expect(only('timings')).toHaveLength(2);
});

test('nothing is reported after the words were sent', () => {
  arm('Draw a chart');
  time += 700;
  send('Draw a chart');
  sent = [];
  early.snuffed('key');
  early.snuffed('edit');
  expect(send('Draw a chart')).toEqual({});
  expect(sent).toEqual([]);
});

test('nothing is reported unless the canvas asked for it', () => {
  early.hear({});
  arm('Draw a chart');
  early.snuffed('edit');
  arm('Draw a chart of the budget');
  expect(send('Draw a chart of the budget')).toEqual({});
  expect(sent).toEqual([]);
  // Another canvas answers on the next connection, and it did not ask.
  early.hear({ type: 'early', mode: 'ready' });
  arm('Draw a chart');
  early.hear({});
  early.snuffed('key');
  expect(send('Draw a chart')).toEqual({});
  expect(only('withdrawn').concat(only('timings'))).toEqual([]);
});

test('to measure, only numbers are reported, never words', () => {
  early.hear({ type: 'early', mode: 'measure' });
  now = { pointed: [{ surface: 's', id: 'secret' }], view: ['hidden'] };
  arm('Draw a chart');
  time += 350;
  early.snuffed('tab');
  time += 1000;
  arm('Draw a chart of the budget');
  time += fuse('Draw a chart of the budget');
  expect(send('Draw a chart of the budget')).toEqual({});
  const { request } = sent[0];
  expect(sent).toEqual([{ type: 'early', is: 'timings', request, bursts: [{ words: 3, gap: 0 }, { words: 3, gap: 1350 }], fuse: 860, stopped: ['tab'], continued: 1 }]);
  expect(JSON.stringify(sent)).not.toMatch(/Draw|chart|budget|secret|hidden|text|pointed|view/);
});

test('a canvas that connects again knows nothing of the fuse that was burning', () => {
  arm('Draw a chart');
  early.hear({ type: 'early', mode: 'ready' });
  sent = [];
  early.snuffed('edit');
  expect(only('withdrawn')).toEqual([]);
  arm('Draw a chart');
  early.hear({});
  early.hear({ type: 'early', mode: 'ready' });
  expect(send('Draw a chart')).toEqual({});
});

test('without a connection the request stays open until its words are on their way', () => {
  arm('Draw a chart');
  online = false;
  time += 700;
  expect(send('Draw a chart')).toEqual({});
  online = true;
  time += 5000;
  // Enter, once the connection is back.
  expect(send('Draw a chart')).toEqual({});
  expect(only('timings')).toEqual([{ type: 'early', is: 'timings', request: sent[0].request, bursts: [{ words: 3, gap: 0 }], fuse: 0, stopped: [], continued: 0 }]);
});

test('words that are given up do not count into the next request', () => {
  arm('Draw a chart');
  const { request } = sent[0];
  time += 300;
  // Escape, or erasing everything: the fuse stops, and the request ends without having been sent.
  early.cleared();
  expect(sent[1]).toEqual({ type: 'early', is: 'withdrawn', request, revision: 1, by: 'edit' });
  early.snuffed('key');
  time += 60000;
  arm('Open the budget');
  expect(sent[2]).toMatchObject({ is: 'armed', revision: 1 });
  expect(sent[2].request).not.toBe(request);
  time += fuse('Open the budget');
  send('Open the budget');
  expect(only('timings')).toEqual([{ type: 'early', is: 'timings', request: sent[2].request, bursts: [{ words: 3, gap: 0 }], fuse: 680, stopped: [], continued: 0 }]);
});

test('words that the viewport carries out itself are taken back from the canvas', () => {
  arm('open three');
  const { request } = sent[0];
  time += fuse('open three');
  const stamp = send('open three');
  early.kept(stamp);
  expect(sent.at(-1)).toEqual({ type: 'early', is: 'withdrawn', request, revision: 1, by: 'here' });
  // Words that were not armed have nothing to take back.
  early.kept({});
  expect(sent).toHaveLength(3);
});
