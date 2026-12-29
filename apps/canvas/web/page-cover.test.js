// Run with `bun test web`.
import { afterEach, expect, test } from 'bun:test';
import { LAYER, coverHere, escape, layered, mayDraw, merged, word } from './page-cover.js';
import { hands } from './page-hands.js';
import { Pages } from './page-tile.js';

// The part that uses a page is one object for every test file. Whatever a test here puts in its place goes again.
const real = { ...hands };
afterEach(() => Object.assign(hands, real, { page: null, lease: null }));

/** Plays the part that uses a page: it remembers what it was asked, and lets go as the real one does. */
function played() {
  const asked = [];
  Object.assign(hands, {
    page: null,
    lease: null,
    take: (_pages, name) => asked.push(['take', name]),
    leave: () => { if (hands.page != null) asked.push(['leave', hands.page]); hands.page = hands.lease = null; },
    travel: (_pages, how) => asked.push(['travel', how]),
  });
  return { asked };
}

/** A key as the window hears it. */
function pressed(pages, where, key = 'Escape') {
  const event = { key, stopped: false, preventDefault() {}, stopImmediatePropagation() { this.stopped = true; } };
  return [escape(pages, event, where), event.stopped];
}

test('a picture is drawn only for an uncovered page in the generation it was taken under', () => {
  const known = { generation: 2, covered: false };
  expect(mayDraw(known, { generation: 2 })).toBe(true);
  expect(mayDraw(known, { generation: 1 })).toBe(false);
  expect(mayDraw({ ...known, covered: true }, { generation: 2 })).toBe(false);
  expect(mayDraw(undefined, { generation: 0 })).toBe(false);
});

test('what was covered here stays covered until the server has caught up', () => {
  const known = { generation: 2, covered: false };
  coverHere(known);
  expect(mayDraw(known, { generation: 2 })).toBe(false);
  // A state from before the cover arrives late: it uncovers nothing.
  const late = merged(known, { generation: 2, covered: false });
  expect(late.covered).toBe(true);
  // The cover has arrived, and then the page is revealed again.
  expect(merged(late, { generation: 3, covered: true }).covered).toBe(true);
  const again = merged(late, { generation: 3, covered: false });
  expect(mayDraw(again, { generation: 3 })).toBe(true);
  expect(mayDraw(again, { generation: 2 })).toBe(false);
});

test('Escape covers the pages unless something above them is open', () => {
  const covered = [], open = [];
  const where = { document: { querySelectorAll: () => open } };
  const pages = { revealed: true, cover: () => covered.push('all') };
  const press = key => {
    const event = { key, stopped: false, preventDefault() {}, stopImmediatePropagation() { this.stopped = true; } };
    return [escape(pages, event, where), event.stopped];
  };
  expect(press('a')).toEqual([false, false]);
  open.push({ dataset: { layer: '30' } });
  expect(press('Escape')).toEqual([false, false]);
  open[0].dataset.layer = '10';
  expect(press('Escape')).toEqual([true, true]);
  expect(covered).toEqual(['all']);
  pages.revealed = false;
  expect(press('Escape')).toEqual([false, false]);
});

test('with the hands the first Escape only lets go, and the next one covers every page', () => {
  const { asked } = played(), covered = [];
  const where = { document: { querySelectorAll: () => [] } };
  const pages = { revealed: true, cover: () => covered.push('all') };
  Object.assign(hands, { page: 'docs', lease: 7 });
  expect(pressed(pages, where)).toEqual([true, true]);
  expect([asked, covered]).toEqual([[['leave', 'docs']], []]);
  expect(pressed(pages, where)).toEqual([true, true]);
  expect([asked, covered]).toEqual([[['leave', 'docs']], ['all']]);
});

test('Escape leaves the hands alone while something above the pages is open', () => {
  const { asked } = played(), covered = [], open = [{ dataset: { layer: '40' } }];
  const where = { document: { querySelectorAll: () => open } };
  const pages = { revealed: true, cover: () => covered.push('all') };
  Object.assign(hands, { page: 'docs', lease: 7 });
  expect(pressed(pages, where)).toEqual([false, false]);
  expect([asked, covered, hands.page]).toEqual([[], [], 'docs']);
});

test('hands that do not let go at once are not asked twice: the second Escape covers', () => {
  const { asked } = played(), covered = [];
  const where = { document: { querySelectorAll: () => [] } };
  const pages = { revealed: true, cover: () => covered.push('all') };
  // It waits for the server before it says that the hands are gone.
  hands.leave = () => asked.push(['leave', hands.page]);
  Object.assign(hands, { page: 'docs', lease: 7 });
  pressed(pages, where);
  pressed(pages, where);
  expect([asked, covered]).toEqual([[['leave', 'docs']], ['all']]);
  // Let go and taken again, the first Escape lets go again.
  hands.page = null;
  layered(pages);
  hands.page = 'docs';
  pressed(pages, where);
  expect([asked.length, covered]).toEqual([2, ['all']]);
});

test('a page in the hands is an open thing of its layer even before its first picture', () => {
  played();
  const host = { dataset: {} };
  layered({ host, revealed: false });
  expect(host.dataset.layer).toBe(undefined);
  hands.page = 'docs';
  layered({ host, revealed: false });
  expect(host.dataset.layer).toBe(LAYER);
  hands.page = null;
  layered({ host, revealed: true });
  expect(host.dataset.layer).toBe(LAYER);
  layered({ host, revealed: false });
  expect(host.dataset.layer).toBe(undefined);
});

test('words about pages do in this window what a movement would', () => {
  const { asked } = played(), said = [];
  const pages = { notice: text => said.push(text) };
  word(pages, { type: 'page-word', word: 'hands', page: 'docs' });
  expect(asked).toEqual([['take', 'docs']]);
  // Another window has the hands: this one sends the page nowhere, and says why.
  word(pages, { type: 'page-word', word: 'back' });
  word(pages, { type: 'page-word', word: 'done' });
  expect([asked.length, said]).toEqual([1, ['Another window uses the page.']]);
  Object.assign(hands, { page: 'docs', lease: 7 });
  word(pages, { type: 'page-word', word: 'back' });
  word(pages, { type: 'page-word', word: 'reload' });
  word(pages, { type: 'page-word', word: 'done' });
  expect(asked.slice(1)).toEqual([['travel', 'back'], ['travel', 'reload'], ['leave', 'docs']]);
  // Nothing else is a word, and a word never reveals by itself.
  for (const other of ['reveal', 'forward', undefined]) word(pages, { type: 'page-word', word: other, page: 'docs' });
  word(pages, { type: 'page-word', word: 'hands' });
  word(pages, undefined);
  expect(asked.length).toBe(4);
});

/** A window with the code, and every socket it opened. */
function reconnecting() {
  const sockets = [], again = [], kept = new Map([['pages-code', '0123abcd']]);
  const where = {
    location: { hash: '', host: 'localhost:1', pathname: '/', search: '' },
    history: { replaceState() {} },
    sessionStorage: { getItem: key => kept.get(key) ?? null, setItem: (key, value) => kept.set(key, value) },
    document: { querySelectorAll: () => [] },
  };
  const connect = () => {
    const socket = { readyState: 0, sent: [], send: text => socket.sent.push(JSON.parse(text)), close: () => { socket.readyState = 3; socket.onclose?.(); } };
    sockets.push(socket);
    return socket;
  };
  const pages = new Pages(), host = { dataset: {}, append() {}, ownerDocument: {} };
  const closed = [];
  const decode = async ({ header }) => ({ of: header, close() { closed.push(header.generation); } });
  pages.start({ host, connect, decode, where, later: open => again.push(open) });
  const enrol = () => {
    const socket = sockets.at(-1);
    socket.readyState = 1;
    socket.onopen();
    socket.onmessage({ data: JSON.stringify({ type: 'enrolled', viewer: sockets.length }) });
    return socket;
  };
  return { pages, host, sockets, again, enrol, closed };
}

const state = (generation, covered) => JSON.stringify({ type: 'pages', pages: [{ name: 'docs', generation, covered, stage: 'open', at: 1, changed: false, hands: null, note: null }] });

function still(generation) {
  const text = new TextEncoder().encode(JSON.stringify({ page: 'docs', generation, document: 1, frame: 1, size: [960, 600], live: false, kind: 'image/jpeg' }));
  const all = new Uint8Array(4 + text.length + 1);
  new DataView(all.buffer).setUint32(0, text.length);
  all.set(text, 4);
  return all.buffer;
}

test('a lost connection takes every picture away, and the window comes back covered', async () => {
  const { pages, host, sockets, again, enrol, closed } = reconnecting();
  const first = enrol();
  first.onmessage({ data: state(0, false) });
  first.onmessage({ data: still(0) });
  await null; await null;
  expect([pages.pictures.size, pages.revealed, host.dataset.layer]).toEqual([1, true, LAYER]);

  first.close();
  // Nothing of a page is left, and nothing is open that Escape would have to close.
  expect([pages.pictures.size, pages.known.size, pages.revealed, host.dataset.layer, closed]).toEqual([0, 0, false, undefined, [0]]);
  expect(again.length).toBe(1);
  again[0]();
  const second = enrol();
  expect(sockets.length).toBe(2);
  // A picture that comes before the server has said how the pages are is not drawn.
  second.onmessage({ data: still(0) });
  await null; await null;
  expect(pages.pictures.size).toBe(0);
  // The server covers on enrolling. A picture from before that, on its way to this window, is too old.
  second.onmessage({ data: state(1, true) });
  second.onmessage({ data: still(0) });
  second.onmessage({ data: still(1) });
  await null; await null;
  expect([pages.pictures.size, pages.revealed]).toEqual([0, false]);
  second.close();
});

test('a picture that was being decoded when the page was covered here is thrown away', async () => {
  const { pages, enrol, closed } = reconnecting();
  const socket = enrol();
  socket.onmessage({ data: state(4, false) });
  socket.onmessage({ data: still(4) });
  // Covered here before the decoding is through: the cover is sent, and the picture never reaches a tile.
  pages.cover();
  expect(socket.sent.at(-1)).toEqual({ type: 'cover' });
  await null; await null;
  expect([pages.pictures.size, closed]).toEqual([0, [4]]);
  // The server's answer to something older does not bring it back.
  socket.onmessage({ data: state(4, false) });
  socket.onmessage({ data: still(4) });
  await null; await null;
  expect([pages.pictures.size, pages.revealed]).toEqual([0, false]);
  socket.close();
});

test('an older state of the server that arrives after a newer one uncovers nothing', () => {
  // The server said that the page was covered for the second time, and then a state from before that arrives.
  const covered = merged(merged(undefined, { generation: 1, covered: false }), { generation: 2, covered: true });
  const late = merged(covered, { generation: 1, covered: false });
  expect(late.covered).toBe(true);
  expect(mayDraw(late, { generation: 1 })).toBe(false);
  // What the server says next counts as always.
  expect(mayDraw(merged(late, { generation: 2, covered: false }), { generation: 2 })).toBe(true);
});
