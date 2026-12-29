// The conversation and the voice on a page that only pretends to be one, with a clock that the tests turn.
import { afterAll, beforeEach, expect, test } from 'bun:test';

// The clock of these tests is theirs alone. Tests in other files run in the same process and wait on the real one.
const real = { setTimeout: globalThis.setTimeout, clearTimeout: globalThis.clearTimeout };
afterAll(() => Object.assign(globalThis, real));

let time = 0, timers = [], frame = null;
/** Every volume control the voice has made. The one that leads out of the page is its mute. */
const gains = [];
const listeners = {};
function element(tag = '') {
  const on = {}, classes = new Set();
  return {
    tag, value: '', textContent: '', children: [], style: { setProperty() {} }, dataset: {}, offsetHeight: 20, clientHeight: 60,
    classList: { add: c => classes.add(c), remove: c => classes.delete(c), contains: c => classes.has(c), toggle: (c, to) => (to ?? !classes.has(c) ? classes.add(c) : classes.delete(c)) },
    addEventListener: (name, act) => { on[name] = act; },
    tell: (name, event) => on[name]({ timeStamp: time, ...event }),
    focus() {}, getBoundingClientRect: () => ({ top: 0 }),
    getContext: () => new Proxy({}, { get: (_, name) => (name === 'createLinearGradient' ? () => ({ addColorStop() {} }) : () => {}), set: () => true }),
  };
}
const elements = {};
const $ = id => (elements[id] ??= element(id));
$('said').children = [Object.assign(element(), { children: [element(), element()] })];
const [said, ahead] = $('said').children[0].children;

Object.assign(globalThis, {
  document: { getElementById: $, documentElement: element() },
  localStorage: { getItem: () => null, setItem() {} },
  matchMedia: () => ({ matches: false }),
  innerHeight: 800, devicePixelRatio: 1,
  addEventListener: (name, act) => { listeners[name] = act; },
  requestAnimationFrame: act => { frame = act; },
  setTimeout: (act, wait = 0) => timers.push({ act, at: time + wait }),
  clearTimeout: id => { if (timers[id - 1]) timers[id - 1].act = null; },
  AudioContext: class {
    state = 'running';
    // Time stands still while it is suspended.
    stood = 0; since = 0;
    get currentTime() { return ((this.state === 'running' ? time : this.since) - this.stood) / 1000; }
    suspend() { if (this.state === 'running') [this.state, this.since] = ['suspended', time]; }
    createAnalyser() { return { connect() {}, fftSize: 0, getFloatTimeDomainData() {} }; }
    destination = 'out';
    createGain() { const gain = { to: null, connect(to) { this.to = to; }, disconnect() {}, gain: { value: 1, setTargetAtTime(value) { this.value = value; } } }; gains.push(gain); return gain; }
    createBuffer(_, length, rate) { return { duration: length / rate, copyToChannel() {} }; }
    createBufferSource() { return { connect() {}, start() {} }; }
    resume() { if (this.state !== 'running') { this.stood += time - this.since; this.state = 'running'; } }
  },
});
Object.defineProperty(performance, 'now', { value: () => time, configurable: true });

const { setTheme } = await import('./palette.js');
const { voice } = await import('./voice.js');
const { talk } = await import('./talk.js');
setTheme('dark');

let sent = [], escaped = [];
voice.start({ began: () => talk.wake(), blocked() {}, hushed: () => talk.hushed() });
let edits = 0, spoken = '';
/** What the composer told about the fuse: `['armed', text, ms]` and `['snuffed', by]`. */
const fuses = [];
talk.start({ changed() {}, resized() {}, spoken: ({ text, to }) => { spoken = text.slice(0, to); }, edited: () => edits++, say: text => text === 'open two' ? 'here' : sent.push(text), escape: busy => escaped.push(busy), armed: (...told) => fuses.push(['armed', ...told]), snuffed: by => fuses.push(['snuffed', by]) });
const words = $('words');

/** Lets time pass, with timers and pictures. */
function pass(ms) {
  for (const end = time + ms; time < end;) {
    time += 10;
    for (const timer of timers) if (timer.act && timer.at <= time) { const { act } = timer; timer.act = null; act(); }
    const draw = frame;
    frame = null;
    draw?.(time);
  }
}
function type(text, event = {}) {
  words.tell('beforeinput');
  words.value += text;
  words.tell('input', { inputType: 'insertText', data: text, isComposing: false, ...event });
}
const write = (text, more) => talk.hear({ type: 'say', line: 'l', text, done: true, aloud: true, ...more });
const tell = (is, more) => voice.hear({ is, ...more });
/** Sound of a length in seconds, as an engine would send it. */
const sound = seconds => voice.play(new Float32Array(Math.round(seconds * 24000)).fill(0.5).buffer);

beforeEach(() => {
  tell('there');
  tell('hush');
  talk.hear({ type: 'mood', mood: 'idle' });
  talk.hear({ type: 'heard', text: 'next', taken: true });
  pass(2000);
  [words.value, sent, escaped] = ['', [], []];
});

test('dictated words send themselves, and typed ones do not', () => {
  type('Move this ');
  pass(2000);
  for (const letter of 'typed ') { type(letter); pass(90); }
  pass(2000);
  expect(sent).toEqual(['Move this']);
  words.value = '';
  type('no ');
  pass(2000);
  expect(sent).toEqual(['Move this', 'no']);
});

test('any change to dictated words gives time again', () => {
  type('Move this ');
  pass(400);
  type('ab');
  pass(3000);
  expect(sent).toEqual([]);
  type(' hello ', { isComposing: true });
  pass(3000);
  expect(sent).toEqual([]);
});

test('dictated words wait for a gesture to end, however long it takes', () => {
  type('What is this ');
  pass(200);
  talk.gesture(true);
  pass(5000);
  expect(sent).toEqual([]);
  // What is dictated in the middle of it waits as well.
  type('and that ');
  pass(5000);
  expect(sent).toEqual([]);
  talk.gesture(false);
  pass(300);
  expect(sent).toEqual([]);
  pass(2000);
  expect(sent).toEqual(['What is this and that']);
  // Typed words do not send themselves after a gesture either.
  words.value = '';
  talk.gesture(true);
  for (const letter of 'typed ') { type(letter); pass(90); }
  talk.gesture(false);
  pass(3000);
  expect(sent).toEqual(['What is this and that']);
});

test('whoever asks hears when dictated words begin to wait and what stops that', () => {
  const told = () => fuses.splice(0);
  told();
  type('Move this ');
  expect(told()).toEqual([['armed', 'Move this', 620]]);
  // More dictated words stop the wait and begin it again.
  pass(200);
  type('over there ');
  expect(told()).toEqual([['snuffed', 'edit'], ['armed', 'Move this over there', 740]]);
  // A gesture stops it, and it begins again when the gesture is over.
  talk.gesture(true);
  expect(told()).toEqual([['snuffed', 'gesture']]);
  talk.gesture(false);
  expect(told()).toEqual([['armed', 'Move this over there', 740]]);
  // So do a key, Tab, and whatever holds the words back. Each is told once, and nothing when no fuse burns.
  for (const [stop, by] of [[() => words.tell('keydown', { key: 'ArrowLeft' }), 'key'], [() => words.tell('keydown', { key: 'Tab' }), 'tab'], [() => talk.hold(), 'key'], [() => talk.wait(), 'tab']]) {
    stop();
    expect(told()).toEqual([['snuffed', by]]);
    stop();
    expect(told()).toEqual([]);
    type('now ');
    told();
  }
  // Enter sends the words as they are, which stops nothing. Neither does a fuse that burns down.
  words.tell('keydown', { key: 'Enter' });
  expect([told(), sent.length]).toEqual([[], 1]);
  type('And this ');
  pass(2000);
  expect([told(), sent.length]).toEqual([[['armed', 'And this', 620]], 2]);
});

test('words light up when they are heard, not when they are written', () => {
  write('Tom is he', { done: false });
  expect([said.textContent, ahead.textContent]).toEqual(['', 'Tom is he']);
  write('Tom is here. Sam is not.');
  tell('comes');
  pass(3000);
  expect(said.textContent).toBe('');
  tell('begins', { line: 'l', from: 0, to: 13 });
  sound(1);
  tell('ends');
  pass(500);
  expect(said.textContent).toMatch(/^Tom/);
  expect(said.textContent).not.toContain('here.');
  tell('begins', { line: 'l', from: 13, to: 24 });
  pass(3000);
  // The second sentence is late, and so are its words.
  expect(said.textContent.trim()).toBe('Tom is here.');
  sound(1);
  tell('ends');
  tell('silent');
  pass(3000);
  expect(said.textContent).toBe('Tom is here. Sam is not.');
});

test('the light waits for sound that is late and never goes back', () => {
  const text = 'One two three four five six seven eight';
  write(text);
  tell('begins', { line: 'l', from: 0, to: text.length });
  sound(0.25);
  let last = 0;
  const steady = ms => {
    for (let i = 0; i < ms; i += 50) {
      pass(50);
      expect(said.textContent.length).toBeGreaterThanOrEqual(last);
      last = said.textContent.length;
    }
  };
  steady(3000);
  expect(last).toBeLessThan(10);
  sound(3);
  tell('ends');
  steady(1500);
  expect(last).toBeLessThan(text.length);
  steady(3000);
  expect(last).toBe(text.length);
});

test('without a voice the words are simply there', () => {
  write('Just text.', { aloud: false });
  expect(said.textContent).toBe('Just text.');
  // Or if it was announced and does not come.
  write('More text.');
  expect(said.textContent).toBe('');
  pass(1000);
  expect(said.textContent).toBe('More text.');
});

test('Escape first stops the voice, also when it is only on its way or its words are unknown', () => {
  type('Keep me');
  for (const come of [() => tell('comes'), () => tell('begins', { line: 'unknown', from: 0, to: 9 })]) {
    come();
    words.tell('keydown', { key: 'Escape' });
    expect(words.value).toBe('Keep me');
    // Nothing that was still under way is heard.
    tell('begins', { line: 'l', from: 0, to: 9 });
    expect(voice.busy).toBe(false);
    // An earlier silence is not the answer yet.
    tell('hush');
    tell('begins', { line: 'l', from: 0, to: 9 });
    expect(voice.busy).toBe(false);
    tell('answer', { goes: false });
  }
  expect(escaped).toEqual([true, true]);
  words.tell('keydown', { key: 'Escape' });
  expect(words.value).toBe('');
  tell('comes');
  expect(voice.busy).toBe(true);
});

test('whoever changes the words is heard, and whoever only moves in them is not', () => {
  const before = edits;
  words.tell('keydown', { key: 'ArrowLeft' });
  expect(edits).toBe(before);
  type('x');
  expect(edits).toBe(before + 1);
  words.tell('keydown', { key: 'Escape' });
  expect([edits, words.value]).toEqual([before + 2, '']);
});

test('only what is heard is talked about, or all of it when there is no voice', () => {
  spoken = '';
  write('Tom is here. Sam is not.');
  tell('comes');
  pass(2000);
  expect(spoken).toBe('');
  tell('begins', { line: 'l', from: 0, to: 13 });
  sound(1);
  tell('ends');
  pass(500);
  expect(spoken).toMatch(/^Tom/);
  expect(spoken).not.toContain('here');
  // Stopped, the rest is shown and nothing more.
  words.tell('keydown', { key: 'Escape' });
  pass(3000);
  expect(said.textContent + ahead.textContent).toBe('Tom is here. Sam is not.');
  expect(spoken).not.toContain('here');
  tell('answer', { goes: false });
  // The same if nothing at all was heard.
  talk.hear({ type: 'heard', text: 'x', taken: 1 });
  spoken = '';
  write('Never heard.');
  tell('comes');
  words.tell('keydown', { key: 'Escape' });
  write('Never heard. Nor this.');
  pass(3000);
  expect([ahead.textContent, spoken]).toEqual(['Never heard. Nor this.', '']);
  tell('answer', { goes: false });
  talk.hear({ type: 'heard', text: 'x', taken: 1 });
  write('Read this.', { aloud: false });
  expect(spoken).toBe('Read this.');
});

test('no correction sends itself, and no fast typing', () => {
  for (const letter of 'no ') { words.tell('keydown', { key: letter }); type(letter); pass(20); }
  pass(3000);
  expect(sent).toEqual([]);
  words.value = '';
  type('Move this ');
  pass(400);
  words.value = 'Move those ';
  words.tell('input', { inputType: 'insertReplacementText', data: 'those', isComposing: false });
  pass(3000);
  expect(sent).toEqual([]);
  words.value = '';
  for (const letter of 'Move this ') { type(letter); pass(10); }
  words.value = 'Move thi ';
  words.tell('input', { inputType: 'deleteContentBackward', data: null, isComposing: false });
  pass(3000);
  expect(sent).toEqual([]);
  // More of the same goes on where it was.
  words.value = '';
  for (const text of ['yes ', 'no ']) for (const letter of text) { type(letter); pass(10); }
  pass(3000);
  expect(sent).toEqual(['yes no']);
  words.value = '';
  words.tell('beforeinput');
  words.value = 'Pasted. ';
  words.tell('input', { inputType: 'insertFromPaste', data: null, isComposing: false });
  pass(3000);
  expect(sent).toEqual(['yes no', 'Pasted.']);
});

test('words that replace others are a correction, and short ones may be typed', () => {
  type('Move red ');
  // The last word is selected, and something is pasted over it.
  Object.assign(words, { selectionStart: 5, selectionEnd: 9 });
  words.tell('beforeinput');
  Object.assign(words, { value: 'Move blue ', selectionStart: 10, selectionEnd: 10 });
  words.tell('input', { inputType: 'insertFromPaste', data: 'blue ', isComposing: false });
  pass(3000);
  expect(sent).toEqual([]);
  // Also in the middle.
  words.tell('beforeinput');
  words.value = 'Move the blue ';
  words.tell('input', { inputType: 'insertFromPaste', data: 'the ', isComposing: false });
  pass(3000);
  expect(sent).toEqual([]);
  for (const text of ['no ', 'I ', 'yes ']) {
    words.value = '';
    for (const letter of text) { type(letter); pass(10); }
    pass(3000);
  }
  expect(sent).toEqual([]);
  words.value = '';
  for (const letter of 'stop ') { type(letter); pass(10); }
  pass(3000);
  expect(sent).toEqual(['stop']);
});

test('a spoken stop keeps lit what was heard, and no more', () => {
  for (const first of ['heard', 'hush']) {
    write('First one. Never said', { done: false });
    tell('begins', { line: 'l', from: 0, to: 11 });
    sound(2);
    pass(700);
    const heard = said.textContent;
    expect(heard).toMatch(/^First/);
    expect(heard).not.toContain('one');
    if (first === 'hush') tell('hush');
    talk.hear({ type: 'heard', text: 'stop', taken: false });
    if (first === 'heard') tell('hush');
    write('First one. Never said');
    pass(3000);
    expect([first, said.textContent, ahead.textContent]).toEqual([first, heard, 'First one. Never said'.slice(heard.length)]);
    talk.hear({ type: 'heard', text: 'next', taken: true });
  }
});

test('words that are going to be heard wait for a slow engine', () => {
  for (const meanwhile of [() => {}, () => talk.hear({ type: 'heard', text: 'undo' })]) {
    write('One.');
    tell('comes');
    pass(300);
    meanwhile();
    pass(20000);
    expect(ahead.textContent).toBe('One.');
    tell('begins', { line: 'l', from: 0, to: 4 });
    sound(2);
    pass(1000);
    expect(said.textContent).toBe('One.');
    tell('hush');
    talk.hear({ type: 'heard', text: 'next', taken: true });
  }
});

test('in a pause no sign of the next sentence lights up', () => {
  write('你好。世界！', { done: false });
  tell('begins', { line: 'l', from: 0, to: 3 });
  sound(1);
  tell('ends');
  tell('silent');
  pass(3000);
  expect([said.textContent, ahead.textContent]).toEqual(['你好。', '世界！']);
});

test('the voice holds its breath while the server thinks about what was said', () => {
  const text = 'One two three four five six seven eight';
  const begin = () => {
    write(text);
    tell('begins', { line: 'l', from: 0, to: text.length });
    sound(3);
    tell('ends');
    pass(1000);
  };
  begin();
  const before = said.textContent;
  expect(before.length).toBeGreaterThan(5);
  type('undo');
  words.tell('keydown', { key: 'Enter' });
  pass(1000);
  expect([sent, said.textContent]).toEqual([['undo'], before]);
  // It goes on where it was.
  talk.hear({ type: 'heard', text: 'undo' });
  tell('answer', { goes: true });
  pass(1000);
  expect(said.textContent.length).toBeGreaterThan(before.length);
  expect(said.textContent.length).toBeLessThan(text.length);

  type('No, wait');
  words.tell('keydown', { key: 'Enter' });
  // What still arrives from before is never heard, and what comes after is.
  tell('begins', { line: 'l', from: 0, to: 9 });
  sound(1);
  talk.hear({ type: 'heard', text: 'No, wait', taken: true });
  tell('hush');
  tell('answer', { goes: false });
  expect(voice.busy).toBe(false);
  begin();
  expect(said.textContent.length).toBeGreaterThan(5);
  // Without the server nobody would ever answer.
  words.tell('keydown', { key: 'Escape' });
  voice.lost();
  tell('there');
  expect(voice.on).toBe(true);
  begin();
  expect(voice.busy).toBe(true);
});

test('words that the page carries out itself do not make the voice wait for an answer', () => {
  const text = 'One two three four five six seven eight';
  write(text);
  tell('begins', { line: 'l', from: 0, to: text.length });
  sound(3);
  tell('ends');
  pass(1000);
  const before = said.textContent;
  type('open two');
  words.tell('keydown', { key: 'Enter' });
  pass(1000);
  // Nobody is going to answer, and it goes on.
  expect([words.value, sent.includes('open two')]).toEqual(['', false]);
  expect(said.textContent.length).toBeGreaterThan(before.length);
  words.tell('keydown', { key: 'Escape' });
  voice.lost();
  tell('there');
});

test('what was heard stays lit, and only that', () => {
  write('First one. ', { done: false });
  tell('begins', { line: 'l', from: 0, to: 11 });
  sound(1);
  tell('ends');
  tell('silent');
  pass(3000);
  write('First one. Another', { done: false });
  expect(said.textContent.trim()).toBe('First one.');
  // Stopped in the middle, the rest stays dark.
  tell('hush');
  tell('begins', { line: 'l', from: 11, to: 18 });
  words.tell('keydown', { key: 'Escape' });
  write('First one. Another one.');
  pass(1000);
  expect([said.textContent.trim(), ahead.textContent]).toEqual(['First one.', 'Another one.']);
});

test('silence lights nothing, and signs light one by one', () => {
  write('Never said.');
  tell('begins', { line: 'l', from: 0, to: 11 });
  voice.play(new Float32Array(48000).buffer);
  pass(1500);
  expect(said.textContent).toBe('');
  tell('hush');
  talk.hear({ type: 'heard', text: 'x', taken: true });
  write('你好吗朋友。世界！');
  tell('comes');
  tell('begins', { line: 'l', from: 0, to: 6 });
  sound(3);
  tell('ends');
  pass(1500);
  expect(said.textContent.length).toBeGreaterThan(0);
  expect(said.textContent.length).toBeLessThan(6);
  pass(5000);
  expect(said.textContent).toBe('你好吗朋友。');
});

test('words go away after a while, and a sentence nobody knows does not stay', () => {
  // Also while the line at the bottom keeps moving.
  talk.hear({ type: 'mood', mood: 'thinking' });
  write('Just text.', { aloud: false });
  pass(15000);
  expect(said.textContent).toBe('');
  write('Heard text.');
  tell('begins', { line: 'l', from: 0, to: 11 });
  sound(1);
  tell('ends');
  tell('silent');
  pass(3000);
  expect(said.textContent).toBe('Heard text.');
  pass(12000);
  expect(said.textContent).toBe('');
  // One that was announced and never came.
  write('Lost text.');
  pass(1000);
  expect(said.textContent).toBe('Lost text.');
  pass(15000);
  expect(said.textContent).toBe('');
  tell('begins', { line: 'unknown', from: 0, to: 9 });
  sound(1);
  tell('ends');
  pass(3000);
  expect(voice.busy).toBe(false);
});

test('in a live conversation the words show while they are said, and new ones take the place of the answer', () => {
  talk.hear({ type: 'heard', text: 'Put', live: 1 });
  talk.hear({ type: 'say', line: 'live-1-2', text: 'There it is.', done: true, aloud: false });
  pass(50);
  expect(said.textContent).toBe('There it is.');
  talk.hear({ type: 'heard', text: 'Put it there.', live: 1 });
  expect($('heard').textContent).toBe('Put it there.');
  pass(50);
  expect(said.textContent).toBe('There it is.');
  talk.hear({ type: 'heard', text: 'And', live: 3 });
  pass(600);
  expect(said.textContent).toBe('');
});

test('half a sentence of a live conversation goes away after its end', () => {
  talk.hear({ type: 'heard', text: 'Tell me', live: 5 });
  talk.hear({ type: 'say', line: 'live-1-6', text: 'Well, the Moon', done: false, aloud: false });
  pass(20000);
  expect(said.textContent).toBe('Well, the Moon');
  talk.ended();
  pass(3000);
  expect(said.textContent).toBe('Well, the Moon');
  pass(6000);
  expect(said.textContent).toBe('');
});

test('a spoken stop leaves the words that were being said, although more was written', () => {
  write('First one.', { line: 'a' });
  tell('begins', { line: 'a', from: 0, to: 10 });
  sound(2);
  tell('ends');
  pass(500);
  const [lit, dark] = [said.textContent, ahead.textContent];
  expect([lit, dark]).toEqual(['First', ' one.']);
  write('Never said.', { line: 'b' });
  talk.hear({ type: 'heard', text: 'stop', taken: false });
  tell('hush');
  // The server says once more how far it got with writing.
  write('Never said.', { line: 'b' });
  pass(1000);
  expect([said.textContent, ahead.textContent]).toEqual([lit, dark]);
  // The next answer takes its place.
  write('Something new.', { line: 'c', aloud: false });
  pass(100);
  expect(said.textContent).toBe('Something new.');
});

test('in scripts without spaces the next sentence waits for its first sound, too', () => {
  write('你好。世界！');
  tell('begins', { line: 'l', from: 0, to: 3 });
  sound(0.5);
  tell('ends');
  tell('begins', { line: 'l', from: 3, to: 6 });
  pass(2000);
  expect(said.textContent).toBe('你好。');
  sound(0.5);
  pass(500);
  expect(said.textContent).toMatch(/^你好。世/);
});

test('a page that goes on in the middle of a sentence lights what was said before', () => {
  write('One two three four.');
  tell('begins', { line: 'l', from: 8, to: 19 });
  pass(20);
  expect(said.textContent).toBe('One two ');
});

test('marks do not make a short word long', () => {
  for (const letter of 'Yes. ') { type(letter); pass(10); }
  pass(3000);
  expect(sent).toEqual([]);
  words.value = '';
  for (const letter of 'Maybe. ') { type(letter); pass(10); }
  pass(3000);
  expect(sent).toEqual(['Maybe.']);
});

test('words come back only to where they do not mix with others', () => {
  expect(talk.takeBack('Make it larger.')).toBe(true);
  expect(talk.takeBack('And blue.', 'Make it larger.')).toBe(true);
  expect(words.value).toBe('Make it larger. And blue. ');
  expect(talk.takeBack('Hello.')).toBe(false);
  expect(words.value).toBe('Make it larger. And blue. ');
  // They wait for the person, who may no longer want them.
  pass(5000);
  expect(sent).toEqual([]);
});

test('what is dictated after words that came back is a sentence of its own', () => {
  talk.takeBack('Make this red.');
  type('Make this red. ');
  pass(3000);
  expect(sent).toEqual(['Make this red. Make this red.']);
});

test('a stop right at the beginning leaves the line that was there', () => {
  for (const ms of [30, 150, 500]) {
    write('First sentence.', { line: `a${ms}` });
    tell('begins', { line: `a${ms}`, from: 0, to: 15 });
    sound(2);
    tell('ends');
    pass(ms);
    write('Second sentence.', { line: `b${ms}` });
    tell('begins', { line: `b${ms}`, from: 0, to: 16 });
    talk.hear({ type: 'heard', text: 'stop', taken: false });
    tell('hush');
    pass(100);
    expect(said.textContent + ahead.textContent).toBe('First sentence.');
    pass(9000);
    talk.hear({ type: 'heard', text: 'next', taken: true });
    pass(2000);
  }
});

test('the words take the focus back, except from what may keep it', () => {
  let focused = 0;
  words.focus = () => focused++;
  words.tell('blur');
  pass(20);
  expect(focused).toBe(1);
  // The person has asked for the keyboard inside the settings.
  document.activeElement = { closest: selector => (selector === '[data-keeps-focus]' ? {} : null) };
  words.tell('blur');
  listeners.focus();
  pass(20);
  expect(focused).toBe(1);
  document.activeElement = null;
  listeners.focus();
  expect(focused).toBe(2);
});

test('a muted voice goes on speaking unheard, and its words keep their time', () => {
  write('One two three four.');
  tell('begins', { line: 'l', from: 0, to: 19 });
  sound(1);
  const gate = gains.find(gain => gain.to === 'out');
  expect(gate.gain.value).toBe(1);
  voice.mute(true);
  expect(gate.gain.value).toBe(0);
  tell('ends');
  pass(600);
  // Half of it is said, though nobody hears it.
  expect([voice.busy, voice.on]).toEqual([true, true]);
  expect(said.textContent.length).toBeGreaterThan(3);
  expect(said.textContent.length).toBeLessThan(19);
  pass(1500);
  expect(said.textContent).toBe('One two three four.');
  voice.mute(false);
  expect(gate.gain.value).toBe(1);
});
