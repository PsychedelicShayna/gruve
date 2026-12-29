// When the numbers show, on a page that only pretends to be one.
import { afterAll, beforeEach, expect, test } from 'bun:test';

const stored = new Map(), listeners = {}, watchers = [], sections = [];
let now = 0, timers = [], ticking = null, loud = { person: 0, voice: 0 };
const clock = {
  performance: { now: () => now },
  setTimeout: (act, wait) => timers.push({ act, at: now + wait }),
  clearTimeout: id => { if (timers[id - 1]) timers[id - 1].act = null; },
  setInterval: act => { ticking = act; return 1; },
  clearInterval: () => { ticking = null; },
};
/** Lets this much time go by, and what was waiting for it happen. */
function pass(ms) {
  now += ms;
  for (const timer of [...timers]) if (timer.act && timer.at <= now) { const { act } = timer; timer.act = null; act(); }
}
/** What the settings give to a part: something to keep a choice in, and a place in the sheet. */
const controls = {
  settings: null,
  prefs: {
    get: key => stored.get(key) ?? null,
    set(key, value) { value === null ? stored.delete(key) : stored.set(key, String(value)); watchers.forEach(([of, follow]) => of === key && follow(value)); },
    watch: (key, follow) => watchers.push([key, follow]),
  },
  section: given => sections.push(given),
};
const window = globalThis.addEventListener;
afterAll(() => { globalThis.addEventListener = window; });
globalThis.addEventListener = (name, act) => { listeners[name] = act; };

const { numbers, Numbers, summary, HOLD, LOUD } = await import('./numbers.js');
let changes = 0, noticed = [];
const heard = (text = 'the second one') => numbers.hear({ type: 'heard', text, live: '1-1' });

beforeEach(() => {
  numbers.listen(false);
  numbers.typed(false);
  controls.prefs.set('numbers', null);
  stored.delete('numbers.said');
  pass(HOLD * 2);
  [changes, noticed] = [0, []];
});
numbers.start({ changed: () => changes++, notice: text => noticed.push(text), controls, levels: () => loud, clock });

test('the rule: words in their place or a voice that was just heard show the numbers', () => {
  const rule = new Numbers();
  expect(rule.shown(0)).toBe(false);
  rule.typing = true;
  expect([rule.shown(0), rule.rest(0)]).toEqual([true, 0]);
  rule.typing = false;
  rule.heard(1000);
  expect([rule.shown(1000), rule.shown(999 + HOLD), rule.shown(1000 + HOLD)]).toEqual([true, true, false]);
  expect([rule.rest(1000), rule.rest(1000 + HOLD)]).toEqual([HOLD, 0]);
  // Something kept that this version does not know counts as never chosen.
  expect([new Numbers('always').mode, new Numbers('sometimes').mode, new Numbers(null).mode]).toEqual(['always', 'speaking', 'speaking']);
});

test('the microphone counts when it hears a voice, and not the room or the answer coming back', () => {
  const rule = new Numbers();
  rule.level({ person: LOUD / 2, voice: 0 }, 0);
  expect(rule.shown(0)).toBe(false);
  rule.level({ person: 0.6, voice: 0.4 }, 0);
  expect(rule.shown(0)).toBe(false);
  rule.level({ person: LOUD, voice: 0 }, 0);
  expect(rule.shown(0)).toBe(true);
});

test('in a live conversation the numbers show while the person is heard, and go a moment after', () => {
  expect(numbers.shown).toBe(false);
  heard();
  expect([numbers.shown, changes]).toEqual([true, 1]);
  pass(HOLD - 100);
  heard('the second one and the fourth');
  pass(HOLD - 100);
  // More words keep them, and they do not flicker in between.
  expect([numbers.shown, changes]).toEqual([true, 1]);
  pass(200);
  expect([numbers.shown, changes]).toEqual([false, 2]);
});

test('what was typed and sent is not speech in a live conversation', () => {
  numbers.hear({ type: 'heard', text: 'numbers' });
  numbers.hear({ type: 'say', line: 'live-1-1', text: 'Here they are.', live: '1-1' });
  expect(numbers.shown).toBe(false);
});

test('the microphone is asked only during a conversation', () => {
  loud = { person: 0.5, voice: 0 };
  expect(ticking).toBe(null);
  numbers.listen(true);
  ticking();
  expect(numbers.shown).toBe(true);
  numbers.listen(false);
  expect(ticking).toBe(null);
  pass(HOLD + 20);
  expect(numbers.shown).toBe(false);
});

test('words in their place show the numbers as long as they are there', () => {
  numbers.typed(true);
  pass(HOLD * 3);
  expect(numbers.shown).toBe(true);
  numbers.typed(false);
  expect(numbers.shown).toBe(false);
});

test('"no numbers" keeps them away while the person speaks and types, until "numbers" is said', () => {
  heard();
  expect(numbers.shown).toBe(true);
  numbers.say('off');
  expect([numbers.shown, numbers.mode, noticed, stored.get('numbers')]).toEqual([false, 'off', ['Numbers off'], 'off']);
  heard();
  numbers.typed(true);
  expect(numbers.shown).toBe(false);
  numbers.typed(false);
  numbers.say('always');
  expect([numbers.shown, numbers.mode, summary()]).toEqual([true, 'always', 'Always']);
  pass(HOLD * 3);
  expect(numbers.shown).toBe(true);
  // Back to showing them by themselves, as the settings do it.
  controls.prefs.set('numbers', 'speaking');
  expect([numbers.shown, summary()]).toEqual([false, 'While speaking']);
});

test('a word that reaches a second window late does not undo what the settings chose since', () => {
  // Two windows share what is kept. The first is told, and then the person chooses in the sheet.
  numbers.say('always', 5000);
  expect([numbers.mode, stored.get('numbers')]).toEqual(['always', 'always']);
  controls.prefs.set('numbers', 'speaking');
  // The copy of the second window, which was busy, arrives only now.
  numbers.say('always', 5000);
  expect([numbers.mode, stored.get('numbers')]).toEqual(['speaking', 'speaking']);
  // It still says what was heard, as every window does.
  expect(noticed).toEqual(['Numbers always on', 'Numbers always on']);
  // An older word that comes after a newer one does not count either, and the next word does.
  numbers.say('off', 4000);
  expect(numbers.mode).toBe('speaking');
  numbers.say('off', 6000);
  expect([numbers.mode, stored.get('numbers')]).toEqual(['off', 'off']);
});

test('what another window of this browser chose counts here as well', () => {
  stored.set('numbers', 'always');
  listeners.storage({ key: 'numbers' });
  expect(numbers.shown).toBe(true);
  stored.delete('numbers');
  listeners.storage({ key: null });
  expect([numbers.shown, numbers.mode]).toEqual([false, 'speaking']);
});

test('the settings have one row for it, which the Voice part takes in, and no part of their own', () => {
  const shown = [], body = { append: row => shown.push(row) };
  expect(sections).toEqual([]);
  let given, drawn = 0;
  const row = { show() { drawn++; } };
  const again = numbers.mount(body, { field: asked => { given = asked; return row; } });
  expect([shown, given.label, given.options.map(option => option.label), given.read()]).toEqual([[row], 'Numbers while speaking', ['On', 'Always on', 'Off'], 'speaking']);
  given.write('off');
  expect([given.read(), numbers.shown, summary()]).toEqual(['off', false, 'Off']);
  // The part that holds the row asks it to show itself again together with its own rows.
  const before = drawn;
  again();
  expect(drawn).toBe(before + 1);
});
