// Run with `bun test web`.
import { expect, test } from 'bun:test';

// What the modules use of a browser.
globalThis.matchMedia = () => ({ matches: true });
globalThis.document = { documentElement: { style: { setProperty() {} }, dataset: {} } };
const { View } = await import('./painter.js');
const { Pages, caption, placeOf, takeCode, unpack } = await import('./page-tile.js');

/** A picture as the server packs it. */
function packed(header, bytes = [1, 2, 3]) {
  const text = new TextEncoder().encode(JSON.stringify(header));
  const all = new Uint8Array(4 + text.length + bytes.length);
  new DataView(all.buffer).setUint32(0, text.length);
  all.set(text, 4);
  all.set(bytes, 4 + text.length);
  return all.buffer;
}

const still = (generation, more = {}) => packed({ page: 'docs', generation, document: 1, frame: 1, size: [960, 600], live: false, kind: 'image/jpeg', ...more });
const state = (more = {}) => JSON.stringify({ type: 'pages', pages: [{ name: 'docs', generation: 0, covered: true, stage: 'asleep', at: null, changed: false, hands: null, note: null, ...more }] });

/** An element that remembers what was done to it. */
function element() {
  const made = { style: {}, dataset: {}, children: [], hidden: false, removed: false, drawn: 0 };
  return Object.assign(made, {
    ownerDocument: { createElement: element },
    append: (...children) => made.children.push(...children),
    remove: () => { made.removed = true; },
    getContext: () => ({ drawImage: () => { made.drawn += 1; } }),
  });
}

/** A window that came with a code, its pages, and the socket they opened. */
function window_(hash = '#pages=0123abcd') {
  const kept = new Map(), sockets = [], said = [], decoding = [];
  const where = {
    location: { hash, host: 'localhost:1', pathname: '/', search: '' },
    history: { replaceState: (_state, _title, address) => { where.location.hash = ''; where.address = address; } },
    sessionStorage: { getItem: key => kept.get(key) ?? null, setItem: (key, value) => kept.set(key, value) },
    document: { querySelectorAll: () => [] },
  };
  const connect = () => {
    const socket = { readyState: 0, sent: [], send: text => socket.sent.push(JSON.parse(text)), close: () => { socket.readyState = 3; socket.onclose?.(); } };
    sockets.push(socket);
    return socket;
  };
  const pages = new Pages(), host = element();
  // A test says when a picture has been decoded.
  const decode = frame => new Promise(done => decoding.push(() => done({ width: 1920, height: 1200, of: frame.header, close() { this.closed = true; } })));
  pages.start({ host, connect, decode, where, notice: text => said.push(text), later: () => {} });
  const enrol = () => { const socket = sockets.at(-1); socket.readyState = 1; socket.onopen(); socket.onmessage({ data: JSON.stringify({ type: 'enrolled', viewer: 4 }) }); return socket; };
  const decoded = async () => { decoding.splice(0).forEach(done => done()); await null; await null; };
  return { pages, host, where, sockets, said, enrol, decoded, kept };
}

test('the code leaves the address at once and stays with the tab', () => {
  const { where, kept, pages } = window_();
  expect([pages.code, where.location.hash, where.address]).toEqual(['0123abcd', '', '/']);
  expect(takeCode({ location: { hash: '' }, history: {}, storage: where.sessionStorage })).toBe('0123abcd');
  expect(kept.size).toBe(1);
  // Anything else behind the address is not a code.
  expect(takeCode({ location: { hash: '#pages=<script>' }, history: {}, storage: { getItem: () => null } })).toBe(null);
});

test('a picture is unpacked into what it is a picture of and its bytes', () => {
  const { header, bytes } = unpack(still(3));
  expect([header.page, header.generation, [...bytes]]).toEqual(['docs', 3, [1, 2, 3]]);
  expect(unpack(new ArrayBuffer(2))).toBe(null);
  expect(unpack(new Uint8Array([0, 0, 0, 99, 1]).buffer)).toBe(null);
  expect(unpack(new Uint8Array([0, 0, 0, 1, 1]).buffer)).toBe(null);
});

test('the caption says how the page is in a word or two', () => {
  const time = () => '09:14', page = { covered: false, stage: 'open', at: 1, changed: false, hands: null, note: null };
  expect(caption(undefined, 4)).toBe('not connected');
  expect(caption({ ...page, covered: true }, 4)).toBe('covered');
  expect(caption({ ...page, at: null, stage: 'loading' }, 4)).toBe('opening…');
  expect(caption(page, 4, time)).toBe('09:14');
  expect(caption({ ...page, changed: true, note: 'stayed here' }, 4, time)).toBe('09:14 · changed · stayed here');
  expect(caption({ ...page, hands: 4 }, 4)).toBe('your hands');
  expect(caption({ ...page, hands: 5 }, 4)).toBe('in use');
  expect(caption({ ...page, stage: 'stopped', why: 'The browser is gone.' }, 4)).toBe('stopped · The browser is gone.');
  // What kept a page from being shown is said beside why it stopped, and a covered tile says what happened to it since.
  const stayed = { ...page, stage: 'stopped', why: 'The page could not be shown.', note: 'stayed: https://elsewhere.example is not listed' };
  expect(caption(stayed, 4)).toBe('stopped · The page could not be shown. · stayed: https://elsewhere.example is not listed');
  expect(caption({ ...page, covered: true, stage: 'asleep', note: 'the browser stopped' }, 4)).toBe('covered · the browser stopped');
  expect(caption({ ...page, covered: true, note: 'stayed: https://elsewhere.example is not listed' }, 4)).toBe('covered');
  expect(caption({ ...page, covered: true, stage: 'stopped', why: 'It stays stopped.' }, 4)).toBe('stopped · It stays stopped.');
});

/** A board with one tile of 640 by 439 around the origin, zoomed and panned. */
function board() {
  const view = new View('s');
  const node = { key: 'p', thing: 'p', at: [0, 0], area: [-320, -219.5, 640, 439], shapes: [], enter: 'pop' };
  view.update({ nodes: [node], bounds: [-320, -219.5, 640, 439] }, 0);
  view.place([0, 0, 1000, 800], 0);
  Object.assign(view.camera, { x: 100, y: -50, zoom: 2 });
  view.pages = { p: 'docs' };
  return view;
}

test('a tile is on the screen where its frame is painted, however the view is zoomed and panned', () => {
  const view = board();
  expect(placeOf(view, 'p', 10000)).toEqual({ x: 500 + (-320 - 100) * 2, y: 400 + (-219.5 + 50) * 2, zoom: 2, w: 640, h: 439, alpha: 1, clip: [0, 0, 1000, 800] });
  expect(placeOf(view, 'gone', 10000)).toBe(null);
  expect(placeOf(new View('t'), 'p', 10000)).toBe(null);
});

test('a window with the code enrols, reveals, shows the still, and covers here before the server hears of it', async () => {
  const { pages, host, enrol, decoded } = window_();
  const socket = enrol(), view = board();
  expect(socket.sent).toEqual([{ type: 'enrol', code: '0123abcd' }]);
  socket.onmessage({ data: state() });
  pages.place([view], 10000);
  const [tile] = host.children, [says, picture] = tile.children;
  expect([says.textContent, picture.hidden, tile.style.transform]).toEqual(['covered', true, 'translate(-340px, 61px) scale(2)']);

  expect(pages.opened(view, 500, 400)).toBe(true);
  expect(pages.opened(view, 5, 5)).toBe(false);
  // A double-click asks for the hands, which reveals the page as well.
  expect(socket.sent.at(-1)).toMatchObject({ type: 'hands', page: 'docs' });
  socket.onmessage({ data: state({ covered: false, stage: 'open' }) });
  socket.onmessage({ data: still(0) });
  await decoded();
  pages.place([view], 10000);
  expect([picture.hidden, picture.width, picture.drawn, pages.revealed, host.dataset.layer]).toEqual([false, 1920, 1, true, 10]);

  // The picture is gone from the screen and from memory when the message leaves.
  socket.send = text => socket.sent.push({ ...JSON.parse(text), hidden: picture.hidden, kept: pages.pictures.size });
  pages.cover();
  expect(socket.sent.at(-1)).toEqual({ type: 'cover', hidden: true, kept: 0 });
  expect([picture.width, pages.revealed, host.dataset.layer]).toEqual([1, false, undefined]);
});

test('a picture of an older generation is never drawn, wherever it was when the page was covered', async () => {
  const { pages, enrol, decoded } = window_();
  const socket = enrol();
  socket.onmessage({ data: state({ covered: false, stage: 'open', generation: 1 }) });
  // Taken before the last cover.
  socket.onmessage({ data: still(0) });
  await decoded();
  expect(pages.pictures.size).toBe(0);
  // Still being decoded when the cover comes: from here, and from the server.
  for (const cover of [() => pages.cover(), () => socket.onmessage({ data: state({ covered: true, generation: 2 }) })]) {
    socket.onmessage({ data: state({ covered: false, stage: 'open', generation: 1 }) });
    pages.known.get('docs').least = 0;
    socket.onmessage({ data: still(1) });
    cover();
    await decoded();
    expect(pages.pictures.size).toBe(0);
  }
  // A state from before the cover made here does not bring the page back.
  pages.cover();
  socket.onmessage({ data: state({ covered: false, stage: 'open', generation: 2 }) });
  expect(pages.revealed).toBe(false);
});

test('without its connection a window shows nothing of a page, and without a code it never asks', async () => {
  const { pages, host, sockets, enrol, decoded } = window_();
  const socket = enrol(), view = board();
  socket.onmessage({ data: state({ covered: false, stage: 'open' }) });
  socket.onmessage({ data: still(0) });
  await decoded();
  pages.place([view], 10000);
  const picture = host.children[0].children[1];
  expect(picture.hidden).toBe(false);
  socket.close();
  expect([picture.hidden, pages.pictures.size, pages.known.size, pages.viewer]).toEqual([true, 0, 0, null]);

  const plain = window_('');
  expect([plain.pages.code, plain.sockets.length]).toEqual([null, 0]);
  plain.pages.reveal('docs');
  expect(plain.said).toEqual(['This window cannot show pages. Open the address the canvas printed.']);
  plain.pages.place([view], 10000);
  expect(plain.host.children[0].children[0].textContent).toBe('not connected');
  expect(sockets.length).toBe(1);
});

test('a code from an earlier run is refused once and not presented again', () => {
  const { pages, sockets, enrol } = window_();
  enrol().onmessage({ data: JSON.stringify({ type: 'refused', what: 'enrol' }) });
  expect([pages.code, sockets.length, sockets[0].readyState]).toEqual([null, 1, 3]);
});

test('the printed address opened in a window that shows the canvas already lets it in', () => {
  // The window came without a code, or with one of an earlier run that was refused.
  const { pages, where, sockets } = window_('');
  expect([pages.code, sockets.length]).toEqual([null, 0]);
  where.location.hash = '#pages=00ff';
  pages.coded(where);
  expect([pages.code, where.location.hash, sockets.length]).toEqual(['00ff', '', 1]);
  // Anything else behind the `#` changes nothing, and a new code takes the place of the one in use.
  where.location.hash = '#elsewhere';
  pages.coded(where);
  expect(sockets.length).toBe(1);
  where.location.hash = '#pages=11ee';
  pages.coded(where);
  expect([pages.code, sockets[0].readyState]).toEqual(['11ee', 3]);
});

test('of two stills that are ready in the wrong order the newer one stays', async () => {
  const { pages, enrol, decoded } = window_();
  const socket = enrol();
  socket.onmessage({ data: state({ covered: false }) });
  socket.onmessage({ data: still(0, { frame: 3 }) });
  await decoded();
  socket.onmessage({ data: still(0, { frame: 2 }) });
  await decoded();
  expect(pages.pictures.get('docs').header.frame).toBe(3);
});
