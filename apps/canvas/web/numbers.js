// When the numbers of the things show. They are there to be said, so they show while the person puts something into
// words: while there are words in their place, and in a live conversation while the person is heard. A word or the
// settings can keep them always, or never, and that stays so in this browser until it is changed back.
// It imports nothing: the page hands it the settings, the microphone and, in tests, a clock.

/** How long the numbers stay after the last sign of speech, in milliseconds. A breath between words does not hide them. */
export const HOLD = 2500;
/** From this loudness on the microphone hears a voice and not the room. The line at the bottom swings from 0.05. */
export const LOUD = 0.08;
/** The voice that answers also reaches the microphone. While it is this loud, the person is not taken to be speaking. */
const ANSWERING = 0.02;
/** How often the microphone is asked during a conversation, in milliseconds. */
const EVERY = 120;
/** Under this name the choice is kept. */
export const KEY = 'numbers';
/** Under this name stands which word was last acted on, as the server numbers them. */
const SAID = 'numbers.said';
export const MODES = [
  { value: 'speaking', label: 'On', summary: 'While speaking' },
  { value: 'always', label: 'Always on', summary: 'Always' },
  { value: 'off', label: 'Off', summary: 'Off' },
];
const known = mode => (MODES.some(({ value }) => value === mode) ? mode : 'speaking');

/** The rule by itself, without a clock or a page. */
export class Numbers {
  constructor(mode) {
    this.mode = known(mode);
    this.typing = false;
    this.until = 0;
  }

  /** The person was heard at this moment. */
  heard(now) {
    this.until = now + HOLD;
  }

  /** How loud the person and the answering voice are at this moment, as `live.levels()` gives it. */
  level({ person, voice }, now) {
    if (voice <= ANSWERING && person >= LOUD) this.heard(now);
  }

  shown(now) {
    return this.mode === 'always' || (this.mode === 'speaking' && (this.typing || now < this.until));
  }

  /** In how many milliseconds what `shown` says changes by itself, or 0 if it does not. */
  rest(now) {
    return this.mode === 'speaking' && !this.typing && now < this.until ? this.until - now : 0;
  }
}

let rule = new Numbers(), handlers = { changed() {}, notice() {} }, controls = null, clock = globalThis;
const time = () => clock.performance.now();
let was = false, fading = 0, asking = 0, row = null;

/** Tells the page when it is different from before, and comes back when the speech has been over for long enough. */
function settle() {
  const now = time(), is = rule.shown(now);
  clock.clearTimeout(fading);
  const rest = rule.rest(now);
  if (rest) fading = clock.setTimeout(settle, rest + 10);
  if (is === was) return;
  was = is;
  handlers.changed();
}

function become(mode) {
  rule.mode = known(mode);
  row?.show(controls.settings);
  settle();
}

export const numbers = {
  get shown() { return was; },
  get mode() { return rule.mode; },

  /**
   * `changed()` when `shown` did, `notice(text, duration)` shows a line, `controls` are the settings, `levels()` says
   * how loud the person and the answering voice are, and `clock` stands in for the window's timers in tests.
   */
  start(given) {
    handlers = given;
    controls = given.controls;
    clock = given.clock || globalThis;
    rule = new Numbers(controls.prefs.get(KEY));
    controls.prefs.watch(KEY, become);
    // Another window of this browser has changed it.
    addEventListener('storage', event => { if (event.key === KEY || event.key === null) become(controls.prefs.get(KEY)); });
    settle();
  },

  /** There are words in their place, or there are none any more. */
  typed(typing) {
    rule.typing = typing;
    settle();
  },

  /** What the server says. In a live conversation the person's words come while they are said. */
  hear(message) {
    if (message.type !== 'heard' || message.live === undefined) return;
    rule.heard(time());
    settle();
  },

  /** A live conversation has begun or ended. The words come late, and the microphone knows at once that someone speaks. */
  listen(on) {
    clock.clearInterval(asking);
    asking = on ? clock.setInterval(() => { rule.level(handlers.levels(), time()); settle(); }, EVERY) : 0;
  },

  /**
   * The person asked for it in a word. That counts until they say otherwise, here or in the settings. `at` is the
   * server's time of the word, the same in every window.
   */
  say(mode, at) {
    // Every window of this browser is told, and they keep the choice in one place. Only the first one sets it, or one
    // that is told late would undo what was chosen in the settings since.
    const fresh = !(Number(controls.prefs.get(SAID)) >= at);
    if (at !== undefined && fresh) controls.prefs.set(SAID, at);
    if (fresh) controls.prefs.set(KEY, mode);
    handlers.notice(mode === 'always' ? 'Numbers always on' : mode === 'off' ? 'Numbers off' : 'Numbers while speaking', 1500);
  },
};

export const summary = () => MODES.find(({ value }) => value === rule.mode).summary;

/**
 * The row of the settings, in the Voice part: one switch is no part of its own. It is the page's own, so it does not
 * wait for the server. `field` makes a row as the sheet does; what comes back shows the row again.
 */
numbers.mount = function (body, { field }) {
  row = field({ kind: 'choice', label: 'Numbers while speaking', options: MODES, read: () => rule.mode, write: mode => controls.prefs.set(KEY, mode) });
  body.append(row);
  row.show(controls.settings);
  return () => row.show(controls.settings);
};
