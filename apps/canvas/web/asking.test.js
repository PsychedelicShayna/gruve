// The question on a page that only pretends to be one, with a clock that the tests turn.
import { beforeEach, expect, test } from 'bun:test';

let time = 0, pressed = null;
function element(tag) {
  const on = {}, classes = new Set();
  const made = {
    tag, id: '', textContent: '', value: '', children: [], attributes: {}, parent: null,
    getBoundingClientRect: () => ({ top: 520 }),
    classList: { add: c => classes.add(c), contains: c => classes.has(c) },
    setAttribute: (name, value) => { made.attributes[name] = value; },
    addEventListener: (name, act) => { on[name] = act; },
    tell: (name, event = {}) => on[name](event),
    append: (...more) => more.forEach(child => { child.parent = made; made.children.push(child); }),
    prepend: child => { child.parent = made; made.children.unshift(child); },
    remove: () => { made.parent.children = made.parent.children.filter(child => child !== made); },
  };
  return made;
}
const talk = element('div'), words = element('input'), root = new Map();
talk.append(element('p'));
Object.assign(globalThis, {
  document: { getElementById: id => ({ talk, words })[id], createElement: element, activeElement: words, documentElement: { style: { setProperty: (name, value) => root.set(name, value), removeProperty: name => root.delete(name) } } },
  innerHeight: 700,
  addEventListener: (name, act, capture) => { if (name === 'keydown' && capture) pressed = act; },
  requestAnimationFrame: act => act(),
});
Object.defineProperty(performance, 'now', { value: () => time, configurable: true });

const { asking } = await import('./asking.js');

let sent = [];
const send = message => sent.push(message);
const ask = (id, text = 'May the assistant read the canvas “Budget”?') => asking.hear({ type: 'ask', id, kind: 'canvases', text }, send);
const question = () => talk.children.find(child => child.id === 'ask');
/** Presses a key as the window gets it. Returns whether the composer still gets it too. */
function press(key, more = {}) {
  let passed = true;
  pressed({ key, ...more, preventDefault() {}, stopImmediatePropagation() { passed = false; } });
  return passed;
}

beforeEach(() => {
  asking.hear({ type: 'ask', done: true }, send);
  sent = [];
  words.value = '';
  document.activeElement = words;
  time += 10_000;
});

test('nothing is there until the server asks, and then one line with three answers', () => {
  expect(question()).toBeUndefined();
  ask(7);
  const [text, answers] = question().children;
  expect(talk.children[0]).toBe(question());
  expect(text.textContent).toBe('May the assistant read the canvas “Budget”?');
  expect(answers.children.map(button => button.textContent)).toEqual(['Yes · enter', 'Always · shift enter', 'No · esc']);
  expect(answers.children.every(button => button.tabIndex === -1)).toBe(true);
  expect(question().classList.contains('on')).toBe(true);
  // It is the topmost thing that Escape can close.
  expect(question().attributes['data-layer']).toBe(40);
});

test('one key answers: Enter for once, Shift and Enter for always, Escape for no', () => {
  for (const [key, more, answer] of [['Enter', {}, 'once'], ['Enter', { shiftKey: true }, 'always'], ['Escape', {}, 'no']]) {
    ask(7);
    time += 600;
    sent = [];
    // The composer does not get the key, or Escape would also stop the assistant.
    expect(press(key, more)).toBe(false);
    expect(sent).toEqual([{ type: 'permit', do: 'answer', id: 7, answer }]);
  }
});

test('a click on a word answers as well, and keeps the focus where it is', () => {
  ask(3);
  const [yes, always, no] = question().children[1].children;
  let kept = false;
  yes.tell('mousedown', { preventDefault() { kept = true; } });
  expect(kept).toBe(true);
  // The second click of two on the question before, which this one has just replaced, is no yes to this one.
  time += 599;
  [yes, always].forEach(button => button.tell('click'));
  expect(sent).toEqual([]);
  no.tell('click');
  time += 1;
  [yes, always].forEach(button => button.tell('click'));
  expect(sent.map(message => message.answer)).toEqual(['no', 'once', 'always']);
});

test('Enter does not answer while it can mean something else', () => {
  // Without a question every key is for the composer.
  expect([press('Enter'), press('Escape')]).toEqual([true, true]);
  ask(7);
  // A key that was on its way when the question appeared.
  time += 599;
  expect(press('Enter')).toBe(true);
  time += 1;
  // Words in the composer: Enter sends them.
  words.value = 'make it red';
  expect([press('Enter'), press('Enter', { shiftKey: true })]).toEqual([true, true]);
  words.value = '';
  // The focus is in a field of something else that is open: Enter belongs to that.
  document.activeElement = element('input');
  expect([press('Enter'), press('Enter', { shiftKey: true })]).toEqual([true, true]);
  // Escape still says no from there: the question is on top of everything.
  expect(press('Escape')).toBe(false);
  expect(sent.splice(0)).toEqual([{ type: 'permit', do: 'answer', id: 7, answer: 'no' }]);
  document.activeElement = words;
  // A key that is held down, or that belongs to an input method.
  expect([press('Enter', { repeat: true }), press('Enter', { isComposing: true }), press('y'), press(' ')]).toEqual([true, true, true, true]);
  expect(sent).toEqual([]);
  expect(press('Enter')).toBe(false);
  expect(sent.length).toBe(1);
});

test('the question stays until the server says it is answered', () => {
  ask(7);
  time += 600;
  press('Enter');
  expect(question()).toBeDefined();
  // Another question's end is not this one's.
  asking.hear({ type: 'ask', id: 6, done: true });
  expect(asking.open).toBe(true);
  asking.hear({ type: 'ask', id: 7, done: true });
  expect([question(), asking.open]).toEqual([undefined, false]);
  expect(press('Enter')).toBe(true);
});

test('the next question takes the place of the last, and a lost connection takes it away', () => {
  ask(7);
  ask(8, 'May the assistant paint on the canvas?');
  expect(talk.children.filter(child => child.id === 'ask').length).toBe(1);
  expect(question().children[0].textContent).toBe('May the assistant paint on the canvas?');
  asking.lost();
  expect(question()).toBeUndefined();
});

test('other messages are not for it', () => {
  asking.hear({ type: 'stage', id: 1 }, send);
  asking.hear({ type: 'permissions', grants: {} }, send);
  expect(question()).toBeUndefined();
});

test('words can answer only the question that was shown when they began', () => {
  // Without words, and with words that began before any question, there is none to answer.
  expect(asking.question).toBeUndefined();
  asking.words('make it');
  ask(7);
  asking.words('make it red');
  expect(asking.question).toBeUndefined();
  // Words that begin under a question are for that one, also when the next has taken its place by the time they go.
  asking.words('');
  asking.words('y');
  asking.words('yes');
  expect(asking.question).toBe(7);
  asking.hear({ type: 'ask', id: 7, done: true }, send);
  ask(8);
  expect(asking.question).toBe(7);
  // Once they are sent or taken back, the next words begin anew.
  asking.words('');
  expect(asking.question).toBeUndefined();
  asking.words('no');
  expect(asking.question).toBe(8);
  asking.words('');
});

test('words that came back, words from before a lost connection and spaces answer nothing', () => {
  // Words the server gave back were said before this question, and so was whatever is added to them.
  ask(8);
  asking.returned();
  asking.words('always use blue');
  expect(asking.question).toBeUndefined();
  asking.words('');
  // A server that starts again counts from one: the 1 a draft began under is not the 1 that is asked then.
  ask(1);
  asking.words('yes');
  expect(asking.question).toBe(1);
  asking.lost();
  expect(question()).toBeUndefined();
  ask(1);
  asking.words('yes please');
  expect(asking.question).toBeUndefined();
  asking.words('');
  // A page that fell behind is told the same question again by the same server. The words still answer it.
  asking.words('yes');
  asking.hear({ type: 'ask', done: true });
  ask(1);
  expect(asking.question).toBe(1);
  asking.words('');
  // Spaces that were there before the question are no words, and sending them empties the composer without a word.
  asking.hear({ type: 'ask', id: 1, done: true }, send);
  asking.words(' ');
  ask(2);
  asking.words(' yes');
  expect(asking.question).toBe(2);
  asking.words('');
});

test('the question says where it begins, so that the sheet stands above it and not on it', () => {
  expect(root.has('--floor')).toBe(false);
  ask(7);
  // From its top to the bottom of the window, and a little air.
  expect(root.get('--floor')).toBe('192px');
  asking.hear({ type: 'ask', id: 7, done: true }, send);
  expect(root.has('--floor')).toBe(false);
});
