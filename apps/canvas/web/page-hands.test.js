// Run with `bun test web`.
import { expect, test } from 'bun:test';
import { fit, hands, toPage } from './page-hands.js';

/** An element that remembers what was done to it. */
function element() {
  const made = { style: {}, dataset: {}, children: [], hidden: false, heard: {}, focused: 0, drawn: [] };
  return Object.assign(made, {
    ownerDocument: { createElement: element },
    append: (...children) => made.children.push(...children),
    addEventListener: (type, heard) => { made.heard[type] = heard; },
    focus: () => { made.focused += 1; },
    getContext: () => ({ drawImage: bitmap => made.drawn.push(bitmap.of) }),
  });
}

/** A window of 1920 by 1100 pixels whose conversation begins at 1000, the pages in it, and what they sent, said and put off. */
function window_() {
  const sent = [], said = [], later = [], heard = {};
  const words = element(), heard_ = { getBoundingClientRect: () => ({ top: where.wordsAt }) }, active = { blurred: 0, blur() { this.blurred += 1; } };
  const where = {
    innerWidth: 1920, innerHeight: 1100, wordsAt: 1000,
    addEventListener: (type, listener) => { heard[type] = listener; },
    document: { activeElement: active, getElementById: id => ({ words, heard: heard_ })[id], querySelectorAll: () => where.open ?? [] },
  };
  const pages = {
    known: new Map([['docs', { name: 'docs', covered: false, hands: null }]]), viewer: 4, host: element(), talk: {}, connected: true,
    send: message => pages.connected && Boolean(sent.push(message)),
    notice: text => said.push(text), later: run => later.push(run), reveal: name => said.push(`reveal ${name}`), wake() {},
  };
  hands.start(pages, where);
  return { pages, where, sent, said, later, heard, words, active };
}

/** A window that has the hands of `docs` with the lease 7 and has drawn the picture 12 of the document 3. */
function inHands() {
  const all = window_(), { pages, sent } = all;
  hands.take(pages, 'docs');
  hands.heard(pages, { type: 'lease', page: 'docs', lease: 7, size: [960, 500] });
  hands.frame(pages, live(12), bitmap(12));
  sent.length = 0;
  const [layer] = pages.host.children, [picture, sink] = layer.children;
  return { ...all, layer, picture, sink };
}

const live = (frame, more = {}) => ({ page: 'docs', generation: 0, document: 3, frame, size: [960, 500], live: true, kind: 'image/jpeg', ...more });
const bitmap = of => ({ width: 1920, height: 1000, of, close() { this.closed = true; } });
/** What a browser says of a pointer or a key, with whether it was kept from going further. */
const event = more => ({ button: 0, timeStamp: 0, stopped: 0, preventDefault() { this.stopped += 1; }, stopImmediatePropagation() { this.stopped += 1; }, ...more });
const aimed = { type: 'input', lease: 7, document: 3, frame: 12 };

test('a point of the window maps to the point of the page that is drawn there', () => {
  // A page of 960 by 600 points drawn twice as large, 100 pixels from the left and 50 from the top.
  const rect = [100, 50, 1920, 1200], size = [960, 600];
  expect(toPage([100, 50], rect, size)).toEqual([0, 0]);
  expect(toPage([1060, 650], rect, size)).toEqual([480, 300]);
  expect(toPage([2020, 1250], rect, size)).toEqual([960, 600]);
  // Zoomed out to a quarter and moved elsewhere, the same points are found.
  expect(toPage([420, 275], [300, 200, 240, 150], size)).toEqual([480, 300]);
});

test('a page is drawn as large as fits in its room, and a click still means the same point after the window changed', () => {
  expect(fit([0, 0, 1920, 1000], [960, 500])).toEqual([0, 0, 1920, 1000]);
  // A room that is too high leaves the rest below, one that is too wide leaves it at both sides.
  expect(fit([0, 0, 960, 1000], [960, 500])).toEqual([0, 0, 960, 500]);
  expect(fit([0, 0, 1920, 500], [960, 500])).toEqual([480, 0, 960, 500]);

  const { pages, where, sent, heard, picture } = inHands();
  expect(picture.style).toEqual({ left: '0px', top: '0px', width: '1920px', height: '1000px' });
  hands.pointer(pages, event({ clientX: 960, clientY: 500 }), 'down');
  expect(sent.at(-1)).toEqual({ ...aimed, kind: 'down', at: [480, 250], button: 0, count: 1, mods: 0 });
  hands.pointer(pages, event({ clientX: 960, clientY: 500 }), 'up');
  // The window gets narrow: the same picture is drawn half as large, in the middle of nothing, at the top.
  Object.assign(where, { innerWidth: 960, innerHeight: 1100 });
  heard.resize();
  expect(picture.style).toEqual({ left: '0px', top: '0px', width: '960px', height: '500px' });
  hands.pointer(pages, event({ clientX: 480, clientY: 250, shiftKey: true, timeStamp: 9000 }), 'down');
  expect(sent.at(-1)).toEqual({ ...aimed, kind: 'down', at: [480, 250], button: 0, count: 1, mods: 8 });
  // Below the picture there is no page: a press there presses nothing.
  const before = sent.length;
  hands.pointer(pages, event({ clientX: 480, clientY: 700, timeStamp: 9900 }), 'down');
  expect(sent.length).toBe(before);
});

test('taking the hands asks the server once, with the room down to the conversation, and not while another window has them', () => {
  const { pages, sent, said } = window_();
  hands.take(pages, 'docs');
  hands.take(pages, 'docs');
  expect(sent).toEqual([{ type: 'hands', page: 'docs', room: [1920, 1000], ask: 1 }]);
  expect([hands.page, hands.lease, pages.talk.away]).toEqual([null, null, undefined]);
  // Refused: it may be asked again.
  hands.heard(pages, { type: 'refused', what: 'hands', page: 'docs', why: 'no', ask: hands.asking });
  pages.known.get('docs').hands = 5;
  hands.take(pages, 'docs');
  expect([sent.length, said]).toEqual([1, ['Another window is using this page.']]);
  // Without a connection the spine says why nothing happens.
  pages.known.get('docs').hands = null;
  pages.connected = false;
  hands.take(pages, 'docs');
  expect([sent.length, said.at(-1), hands.asked]).toEqual([1, 'reveal docs', null]);
});

test('with the lease the page takes the window and the words give up the focus, and without it everything is as before', () => {
  const { pages, sent, said, words, active } = window_();
  hands.take(pages, 'docs');
  hands.heard(pages, { type: 'lease', page: 'docs', lease: 7, size: [960, 500] });
  const [layer] = pages.host.children, [picture, sink] = layer.children;
  expect([hands.page, hands.lease, layer.hidden, layer.dataset.layer, sink.focused, pages.talk.away, active.blurred]).toEqual(['docs', 7, false, 10, 1, true, 1]);
  expect(said.at(-1)).toContain('Escape');
  hands.frame(pages, live(12), bitmap(12));
  expect(picture.width).toBe(1920);
  // The server took them away, for instance because the page was covered elsewhere: nothing is sent back.
  sent.length = 0;
  hands.heard(pages, { type: 'lease', page: 'docs', lease: null, why: null });
  expect([hands.page, hands.lease, layer.hidden, layer.dataset.layer, picture.width, pages.talk.away, words.focused, sent]).toEqual([null, null, true, undefined, 1, false, 1, []]);
  // Nothing reaches the page any more.
  hands.pointer(pages, event({ clientX: 10, clientY: 10 }), 'down');
  expect(hands.key(pages, event({ key: 'a', code: 'KeyA' }), true)).toBe(false);
  hands.travel(pages, 'back');
  hands.leave(pages);
  expect(sent).toEqual([]);
});

test('every live picture is acknowledged and only the newest is drawn', () => {
  const { pages, sent, picture } = inHands();
  const late = bitmap(11), next = bitmap(13), other = bitmap(14);
  hands.frame(pages, live(13, { document: 4 }), next);
  // One that was decoded more slowly arrives after a newer one.
  hands.frame(pages, live(11), late);
  hands.frame(pages, live(14, { page: 'other' }), other);
  expect(sent).toEqual([{ type: 'ack', frame: 13 }, { type: 'ack', frame: 11 }, { type: 'ack', frame: 14 }]);
  expect([picture.drawn, late.closed, next.closed, other.closed]).toEqual([[12, 13], true, true, true]);
  // Input is aimed at what is drawn.
  hands.wheel(pages, event({ clientX: 192, clientY: 100, deltaX: 0, deltaY: 3, deltaMode: 1 }));
  expect(sent.at(-1)).toEqual({ type: 'input', lease: 7, document: 4, frame: 13, kind: 'wheel', at: [96, 50], by: [0, 120], mods: 0 });
});

test('before a picture is drawn there is nothing to aim at, so nothing is sent', () => {
  const { pages, sent } = window_();
  hands.take(pages, 'docs');
  hands.heard(pages, { type: 'lease', page: 'docs', lease: 7, size: [960, 500] });
  sent.length = 0;
  hands.pointer(pages, event({ clientX: 10, clientY: 10 }), 'down');
  hands.wheel(pages, event({ clientX: 10, clientY: 10, deltaX: 0, deltaY: 100 }));
  expect(hands.key(pages, event({ key: 'a', code: 'KeyA', keyCode: 65 }), true)).toBe(true);
  expect(sent).toEqual([]);
});

test('of many movements the latest is sent, and before whatever comes after it', () => {
  const { pages, sent, later } = inHands();
  for (const clientX of [100, 200, 300]) hands.pointer(pages, event({ clientX, clientY: 100 }), 'move');
  expect([sent.length, later.length]).toEqual([0, 1]);
  later.shift()();
  expect(sent).toEqual([{ ...aimed, kind: 'move', at: [150, 50], mods: 0 }]);
  hands.pointer(pages, event({ clientX: 400, clientY: 100 }), 'move');
  hands.pointer(pages, event({ clientX: 400, clientY: 100, timeStamp: 50 }), 'down');
  hands.pointer(pages, event({ clientX: 400, clientY: 100, timeStamp: 90 }), 'up');
  // The same place again, soon: the page hears a double click.
  hands.pointer(pages, event({ clientX: 402, clientY: 100, timeStamp: 300 }), 'down');
  expect(sent.slice(1).map(({ kind, at, count }) => [kind, at[0], count])).toEqual([['move', 200, undefined], ['down', 200, 1], ['up', 200, 1], ['down', 201, 2]]);
  // What was put off finds nothing left to send.
  later.shift()();
  expect(sent.length).toBe(5);
});

test('a blur during a press sends the release, and the board has the window again', () => {
  const { pages, sent, heard, layer, picture, words } = inHands();
  hands.pointer(pages, event({ clientX: 960, clientY: 500 }), 'down');
  hands.key(pages, event({ key: 'Shift', code: 'ShiftLeft', keyCode: 16, shiftKey: true }), true);
  sent.length = 0;
  heard.blur();
  // One message: the server knows what is down and lets go of all of it.
  expect(sent).toEqual([{ type: 'release', lease: 7 }]);
  expect([hands.page, hands.lease, hands.buttons.size, layer.hidden, picture.width, pages.talk.away, words.focused]).toEqual([null, null, 0, true, 1, false, 1]);
  // A second blur has nothing to let go of.
  heard.blur();
  expect(sent.length).toBe(1);
});

test('a lost connection and a cover leave the hands without a word to the server', () => {
  for (const way of ['lost', 'covered']) {
    const { pages, sent, layer } = inHands();
    if (way === 'lost') hands.lost(pages);
    else {
      pages.known.get('docs').covered = true;
      hands.heard(pages, { type: 'pages', pages: [] });
    }
    expect([way, hands.lease, layer.hidden, pages.talk.away, sent]).toEqual([way, null, true, false, []]);
  }
});

test('every key goes to the page and to nothing else, but Escape is not swallowed', () => {
  const { pages, where, sent, heard } = inHands();
  const escape = event({ key: 'Escape', code: 'Escape', keyCode: 27 });
  expect([heard.keydown(escape), escape.stopped, sent.length]).toEqual([false, 0, 0]);
  const letter = event({ key: 'A', code: 'KeyA', keyCode: 65, shiftKey: true }), tab = event({ key: 'Tab', code: 'Tab', keyCode: 9 });
  expect([heard.keydown(letter), heard.keyup(letter), heard.keydown(tab), letter.stopped, tab.stopped]).toEqual([true, true, true, 4, 2]);
  const copy = event({ key: 'c', code: 'KeyC', keyCode: 67, ctrlKey: true, repeat: true });
  heard.keydown(copy);
  expect(sent).toEqual([
    { ...aimed, kind: 'key', down: true, key: 'A', code: 'KeyA', vk: 65, text: 'A', repeat: false, mods: 8 },
    { ...aimed, kind: 'key', down: false, key: 'A', code: 'KeyA', vk: 65, text: null, repeat: false, mods: 8 },
    { ...aimed, kind: 'key', down: true, key: 'Tab', code: 'Tab', vk: 9, text: null, repeat: false, mods: 0 },
    { ...aimed, kind: 'key', down: true, key: 'c', code: 'KeyC', vk: 67, text: null, repeat: true, mods: 2 },
  ]);
  // With something open above the page, such as a sheet, the keys are that thing's.
  where.open = [{ dataset: { layer: '30' } }];
  const above = event({ key: 'a', code: 'KeyA', keyCode: 65 });
  expect([heard.keydown(above), above.stopped, sent.length]).toEqual([false, 0, 4]);
});

test('words that arrive whole, as dictated ones do, go to the page, and the clipboard does not', () => {
  const { pages, sent, sink } = inHands();
  // No key went down: the words are simply there, in the field nobody sees.
  sink.value = 'Budget for May';
  sink.heard.input(event({ inputType: 'insertText' }));
  expect([sent, sink.value]).toEqual([[{ ...aimed, kind: 'text', text: 'Budget for May' }], '']);
  // Words that are still being put together wait until they are.
  sink.value = 'Bud';
  sink.heard.input(event({ isComposing: true }));
  expect(sent.length).toBe(1);
  sink.value = 'Budget';
  sink.heard.compositionend(event({}));
  expect([sent.at(-1).text, sink.value]).toEqual(['Budget', '']);
  const paste = event({ inputType: 'insertFromPaste' }), typed = event({ inputType: 'insertText' });
  sink.heard.beforeinput(paste);
  sink.heard.beforeinput(typed);
  expect([paste.stopped, typed.stopped, sent.length]).toEqual([1, 0, 2]);
});

test('going back and loading again name the lease', () => {
  const { pages, sent } = inHands();
  hands.travel(pages, 'back');
  hands.travel(pages, 'reload');
  expect(sent).toEqual([{ type: 'navigate', lease: 7, how: 'back' }, { type: 'navigate', lease: 7, how: 'reload' }]);
});

test('hands that come after the window was left are given back', () => {
  const { pages, sent, heard } = window_();
  hands.take(pages, 'docs');
  // The person looks elsewhere while the page is still opening.
  heard.blur();
  sent.length = 0;
  hands.heard(pages, { type: 'lease', page: 'docs', lease: 7, size: [960, 500] });
  expect(sent).toEqual([{ type: 'release', lease: 7 }]);
  expect([hands.page, hands.lease]).toEqual([null, null]);
});

test('"done" and "hide the pages" that arrive as text are ways out and never typed into the page', () => {
  const first = inHands();
  first.sink.value = 'Budget';
  hands.written(first.pages, {}, 'input');
  expect(first.sent.at(-1)).toEqual({ ...aimed, kind: 'text', text: 'Budget' });
  first.sink.value = ' Done. ';
  hands.written(first.pages, {}, 'input');
  expect(first.sent.at(-1)).toEqual({ type: 'release', lease: 7 });
  expect(hands.lease).toBe(null);

  const second = inHands(), covered = [];
  second.pages.cover = () => covered.push('all');
  second.sink.value = 'hide the pages';
  hands.written(second.pages, {}, 'input');
  expect([covered, second.sent]).toEqual([['all'], []]);
});

test('the words do not get the focus back while a page is used', () => {
  const { heard, sink, pages } = inHands(), had = sink.focused;
  // A sheet closes and gives the focus to the words, as it does on the board.
  heard.focusin({ target: { id: 'words' } });
  expect(sink.focused).toBe(had + 1);
  heard.focusin({ target: { id: 'elsewhere' } });
  expect(sink.focused).toBe(had + 1);
  hands.leave(pages);
  heard.focusin({ target: { id: 'words' } });
  expect(sink.focused).toBe(had + 1);
});

test('letting go and asking again at once keeps the hands that come, whatever is still said of the lease before', () => {
  const { pages, sent } = inHands();
  hands.leave(pages);
  hands.take(pages, 'docs');
  // The server says that the lease this window gave back is over. That answers nothing that was asked since.
  hands.heard(pages, { type: 'lease', page: 'docs', lease: null, ended: 7, why: null });
  expect(hands.asked).toBe('docs');
  hands.heard(pages, { type: 'lease', page: 'docs', lease: 8, size: [960, 500] });
  expect([hands.page, hands.lease]).toEqual(['docs', 8]);
  expect(sent.map(message => message.type)).toEqual(['release', 'hands']);
  // Said twice, it is no way out of the lease that came after.
  hands.heard(pages, { type: 'lease', page: 'docs', lease: null, ended: 7, why: null });
  expect(hands.lease).toBe(8);
  // The end of the lease it has is one.
  hands.heard(pages, { type: 'lease', page: 'docs', lease: null, ended: 8, why: null });
  expect([hands.page, hands.lease]).toEqual([null, null]);
});

test('a refusal that comes late answers the request it names, not the one that waits', () => {
  const { pages } = window_();
  hands.take(pages, 'docs');
  hands.leave(pages);
  hands.take(pages, 'docs');
  hands.heard(pages, { type: 'refused', what: 'hands', page: 'docs', why: 'The page is covered.', ask: 1 });
  expect(hands.asked).toBe('docs');
  hands.heard(pages, { type: 'lease', page: 'docs', lease: 3, size: [960, 500] });
  expect(hands.lease).toBe(3);
  hands.leave(pages);
  hands.take(pages, 'docs');
  hands.heard(pages, { type: 'refused', what: 'hands', page: 'docs', why: 'no', ask: 3 });
  expect(hands.asked).toBe(null);
});

test('a page that was covered elsewhere and is asked for again keeps the hands that come', () => {
  const { pages, sent } = inHands();
  pages.known.get('docs').covered = true;
  hands.heard(pages, { type: 'pages' });
  expect(hands.lease).toBe(null);
  pages.known.get('docs').covered = false;
  hands.take(pages, 'docs');
  // The server's word that the covered lease is over comes only now. It says nothing of what was asked since.
  hands.heard(pages, { type: 'lease', page: 'docs', lease: null, ended: 7, why: null });
  expect(hands.asked).toBe('docs');
  hands.heard(pages, { type: 'lease', page: 'docs', lease: 8, size: [960, 500] });
  expect(hands.lease).toBe(8);
  expect(sent.map(message => message.type)).toEqual(['hands']);
});

test('a refusal that names no request, or an older one, leaves the request that waits alone', () => {
  const { pages, sent } = window_();
  pages.known.set('notes', { name: 'notes', covered: false, hands: null });
  hands.take(pages, 'notes');
  hands.take(pages, 'docs');
  hands.heard(pages, { type: 'refused', what: 'hands', page: 'notes', why: 'no', ask: sent[0].ask });
  hands.heard(pages, { type: 'refused', what: 'hands', page: 'notes', why: 'no' });
  expect(hands.asked).toBe('docs');
  hands.heard(pages, { type: 'lease', page: 'docs', lease: 3, size: [960, 500] });
  expect(hands.lease).toBe(3);
  hands.leave(pages);
});
