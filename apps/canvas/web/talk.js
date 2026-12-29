// The conversation at the bottom of the viewport: what was heard, what is said, a line that shows the assistant's mood,
// and a place for words. That place always has the focus, so typing, pasting and dictation work without a click.
import { color, css } from './palette.js';
import { voice } from './voice.js';
import { live } from './live.js';

const $ = id => document.getElementById(id);
const still = matchMedia('(prefers-reduced-motion: reduce)');

let handlers;
let fade, busy = false;
/** The assistant's latest texts by their line. The voice can still be in one while the next is being written. */
const lines = new Map();
let saying = null;
/** What the person said last in a live conversation, by its turn. */
let turn = null;

export const talk = {
  typing: false,

  /**
   * `spoken({ line, text, to, done })` when more words have been said, `say(text)`, which returns whether the words are on their way, `edited(text)` when the person changes the words to this, `escape(busy)`,
   * and `changed()` when `typing` changed. If given, `armed(text, ms)` when dictated words begin to wait `ms` before they send themselves, and `snuffed(by)` when something stops that: 'edit', 'key', 'composition', 'tab' or 'gesture'.
   */
  start(given) {
    handlers = given;
    const words = $('words');
    // What the next change replaces is only known before it.
    words.addEventListener('beforeinput', () => { [before, replaces] = [words.value, words.selectionStart !== words.selectionEnd]; });
    words.addEventListener('input', event => {
      handlers.edited(words.value);
      typed(words.value !== '');
      // Whatever changes the words, by a key or not, they may not be finished yet.
      snuff(event.isComposing ? 'composition' : 'edit');
      if (dictated(event)) burn();
    });
    words.addEventListener('keydown', event => {
      if (MODIFIERS.includes(event.key)) return;
      // Enter sends the words as they are, which stops nothing.
      const sends = event.key === 'Enter' && !event.isComposing;
      snuff(sends ? undefined : event.key === 'Tab' ? 'tab' : 'key');
      if (sends) send();
      if (event.key === 'Escape') {
        // Stopping comes first, and keeps what was dictated in the meantime.
        const stops = busy || Boolean(saying) || voice.busy || waits;
        if (stops) voice.stop();
        if (stops || words.value === '') return handlers.escape(stops);
        words.value = '';
        handlers.edited('');
        typed(false);
      }
    });
    // The words have the focus unless the person has moved it into something that may keep it, such as the settings.
    // Part hands (browser lane): while a page has the hands, `talk.away` is set and the words give up the focus.
    const focus = () => talk.away || document.activeElement?.closest?.('[data-keeps-focus]') || words.focus({ preventScroll: true });
    words.addEventListener('blur', () => setTimeout(focus));
    addEventListener('focus', focus);
    focus();
    requestAnimationFrame(wave);
  },

  /** Gives the person more time before dictated words are sent, because they are still doing something. */
  linger() {
    if (fuse) burn();
  },

  /**
   * Keeps dictated words from being sent while the person is in the middle of a gesture, however long it takes. They
   * get their time again when it is over, so what the gesture was about is sent before them.
   */
  gesture(on) {
    if (on === held) return;
    held = on;
    if (on && fuse) burn();
    else if (!on && pending) burn();
  },

  /** Keeps dictated words from being sent by themselves, as any key in them does. */
  hold() {
    snuff('key');
  },

  /** How much of the window's bottom the conversation takes. Short replies do not change it, so the picture keeps still. */
  height() {
    return Math.max(222, innerHeight - $('heard').getBoundingClientRect().top + 24);
  },

  hear(message) {
    if (message.type === 'mood') feel(message.mood);
    // In a live conversation the words come while they are said. Only new ones take the place of the last answer.
    if (message.type === 'heard' && message.live !== undefined) {
      show('heard', message.text);
      if (turn !== message.live) {
        turn = message.live;
        lines.clear();
        waits = false;
        say('');
      }
      fadeAfter(10000);
    } else if (message.type === 'heard') {
      show('heard', message.text);
      // "Stop" ends what is being said, and it stays visible how far that got. Words that act by themselves, such as
      // "undo", do not even interrupt it.
      if (message.taken === false) this.hushed();
      else if (message.taken || !(saying || waits || voice.busy)) {
        lines.clear();
        waits = false;
        say('');
      }
      fadeAfter(10000);
    }
    if (message.type === 'say' && message.text.trim()) {
      if (message.line.startsWith('live-')) live.says(message.line);
      lines.set(message.line, { ...lines.get(message.line), text: message.text, done: message.done, aloud: message.aloud && voice.on, at: performance.now() });
      if (!saying) unsaid();
      // Long enough to read it twice.
      if (message.done) fadeAfter(5000 + message.text.length * 70);
    }
  },

  /** The live conversation is over, and what its voice was just saying does not go on. */
  ended() {
    const [id, line] = [...lines].at(-1) || [];
    if (id?.startsWith('live-')) fadeAfter(5000 + line.text.length * 70);
  },

  /** Puts words back into their place, after `there` if only that is in it. Returns whether that was so. */
  takeBack(text, there = '') {
    if ($('words').value.trimEnd() !== there) return false;
    // What is dictated next does not begin with a space.
    $('words').value = `${there && `${there} `}${text} `;
    typed(true);
    return true;
  },

  /** Draws the line again, in the colours of another theme. */
  recolour() {
    if (asleep) drawWave();
  },

  /** What has not been heard by now will not be. */
  hushed() {
    for (const line of lines.values()) line.hushed ||= line.aloud;
    if (lines.has(saying?.line)) lines.get(saying.line).shown = true;
    // The next words can come before the next picture, and they are not what was being said.
    const over = saying;
    saying = null;
    if (over) fadeAfter(5000);
  },

  /** Dictated words are not sent by themselves after all. They stay for the person to send. */
  wait: () => snuff('tab'),

  /** Lets the line move again, for example because the voice begins. */
  wake() {
    if (asleep) { asleep = false; requestAnimationFrame(wave); }
  },
};

function send() {
  snuff();
  const words = $('words'), text = words.value.trim();
  // Without a connection the words stay, so that nobody has to repeat them.
  const sent = text && handlers.say(text);
  if (text && !sent) return;
  // Words that the page carried out itself never reach the server, which would have to answer for the voice to go on.
  if (sent && sent !== 'here') voice.hold();
  words.value = '';
  typed(false);
}

// ---------- dictation ----------
// Dictated words are sent by themselves after a moment, so that nobody has to reach for a key. A line that burns down
// shows how long that moment is, and any change or key stops it, to correct the words first. Keys such as Shift do not,
// because dictation programs press them, too.
const MODIFIERS = ['Shift', 'Control', 'Alt', 'Meta', 'AltGraph'];
let fuse = 0, held = false, pending = false, burst = [], lastInput = 0, before = '', replaces = false;

/**
 * Whether new words came from a dictation program: all at once, or faster than anyone types, with a space at the end. A
 * correction never counts, whoever makes it, because more of them may follow.
 */
function dictated({ inputType, data, timeStamp, isComposing }) {
  const { value } = $('words'), gap = timeStamp - lastInput;
  // New words come after those that are there and replace none of them.
  const text = !replaces && value.startsWith(before) ? value.slice(before.length) : '';
  lastInput = timeStamp;
  if (isComposing || !text || !['insertText', 'insertFromPaste'].includes(inputType)) { burst = []; return false; }
  if (inputType === 'insertFromPaste' || text.length > 1) { burst = []; return /\S\s$/.test(text); }
  if (gap >= 30) burst = [];
  burst.push({ text, at: timeStamp });
  const typed = burst.map(letter => letter.text).join('');
  // Programs leave about 12 ms from letter to letter. Fast fingers manage that for a short word such as "no", but not for
  // a longer one. So a short word that a program types waits for Enter, unless it follows others.
  const pace = (timeStamp - burst[0].at) / (burst.length - 1);
  const letters = typed.replace(/[^\p{L}\p{N}]/gu, '').length;
  return /\S\s$/.test(typed) && new Set(typed).size > 2 && (letters > 6 || (letters > 3 && pace < 16));
}

function burn() {
  // In the middle of a gesture the words only wait, and that stops a fuse like anything else.
  snuff(held ? 'gesture' : undefined);
  if (held) { pending = true; return; }
  const count = $('words').value.trim().split(/\s+/).length, duration = 500 + Math.min(count * 60, 900);
  $('talk').style.setProperty('--burn', `${duration}ms`);
  // Reading a size makes the browser notice that the animation begins again.
  void $('fuse').offsetWidth;
  $('talk').classList.add('sending');
  fuse = setTimeout(send, duration);
  // Preparing early (early.js): these words send themselves now unless something stops them.
  handlers.armed?.($('words').value.trim(), duration);
}

/** `by` is what stops the fuse. Without it nothing does: it burned down, or begins again. */
function snuff(by) {
  // Preparing early (early.js).
  if (fuse && by) handlers.snuffed?.(by);
  clearTimeout(fuse);
  fuse = 0;
  pending = false;
  $('talk').classList.remove('sending');
}

// ---------- captions ----------
function show(id, text) {
  const line = $(id);
  line.classList.toggle('on', text !== '');
  if (text) {
    line.textContent = text;
    handlers.resized();
  } else {
    clear(line, line);
  }
}

/** Frees the room of a line once it has faded out. */
function clear(line, ...parts) {
  setTimeout(() => {
    if (line.classList.contains('on')) return;
    for (const part of parts) part.textContent = '';
    handlers.resized();
  }, 500);
}

let written = '', lit = 0;
/** The words that are shown are going to be heard, as far as anyone knows. */
let waits = false;
/** Where a word is over. */
const NEXT = /\s|$|(?<=[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Thai}])|(?=[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Thai}])/u;

/**
 * Shows a text of the assistant. With `at`, only the words before that place have been said, and `end` is where the
 * sentence ends that is being said. No light goes beyond `most`.
 */
function say(text, at = text.length, end = text.length, most = end) {
  const line = $('said'), [whole] = line.children, [said, ahead] = whole.children;
  line.classList.toggle('on', text !== '');
  if (!text) {
    [written, lit] = ['', 0];
    return clear(line, said, ahead);
  }
  // A word lights up when it begins, and in scripts without spaces every sign does.
  const between = at === 0 || /\s/.test(text[at - 1]) || /\s/.test(text[at]);
  const cut = at < text.length && !between ? Math.min(at + 1 + text.slice(at + 1).search(NEXT), Math.max(at, most)) : at;
  if (written === text && lit === cut) return;
  clearTimeout(fade);
  const grown = written !== text;
  [written, lit] = [text, cut];
  said.textContent = text.slice(0, cut);
  ahead.textContent = text.slice(cut);
  // Of a long text the end shows. While it is being said, that has to be the end of the sentence.
  if (whole.offsetHeight > line.clientHeight + 2) ahead.textContent = text.slice(cut, Math.max(cut, end));
  if (grown) handlers.resized();
}

/** Lets the words go after a while, but not before they have been said. */
function fadeAfter(time) {
  clearTimeout(fade);
  if (saying) return;
  fade = setTimeout(() => {
    // An engine can take a while before it begins.
    if (waits || voice.busy) return fadeAfter(time);
    lines.clear();
    show('heard', '');
    say('');
  }, time);
}

/** Keeps the words in step with the voice. */
function follow() {
  const now = voice.now(), line = now && lines.get(now.line);
  if (line) {
    const at = Math.floor(now.at);
    // Before its first sound, a sentence has no word that could light up.
    say(line.text, at, now.to, now.begun ? now.to : at);
    if (now.begun || at > 0) [line.heard, line.most] = [Math.max(line.heard ?? 0, at), now.begun ? now.to : at];
    handlers.spoken({ line: now.line, text: line.text, to: lit, done: line.done });
    saying = now;
  } else if (!voice.busy) {
    const over = saying;
    saying = null;
    unsaid();
    if (over) fadeAfter(5000);
  }
}

/** Shows the latest text while the voice is silent. If it is going to be heard, its words light up only then. */
function unsaid() {
  const all = [...lines];
  // After "stop" the words stay of which something was heard, or that were about to be, and not those still to come.
  const [id, line] = all.findLast(([, line]) => !line.hushed || line.heard !== undefined) || all.find(([, line]) => line.shown) || all.at(-1) || [];
  if (!line) return;
  // What the person did not want to hear stays as it is.
  const dark = () => say(line.text, line.heard ?? 0, line.text.length, line.most ?? 0);
  if (line.hushed) { waits = false; return dark(); }
  // After its end, the voice gets a moment to announce itself. If it does not, the text stands for itself.
  waits = line.aloud && voice.on && (voice.busy || !line.done || performance.now() - line.at < 700);
  const was = lit;
  if (waits) dark(); else say(line.text);
  if (waits) talk.wake();
  else {
    // Now that it is clear that nobody will say it, there is time to read it.
    if (line.done && lit > was) fadeAfter(5000 + line.text.length * 70);
    // Of what was heard in part, the rest is only shown. Nobody talks about it.
    if (line.heard === undefined) handlers.spoken({ line: id, text: line.text, to: line.text.length, done: line.done });
  }
}

function typed(typing) {
  if (talk.typing === typing) return;
  talk.typing = typing;
  $('talk').classList.toggle('typing', typing);
  handlers.changed();
}

// ---------- the line ----------
// How high the line swings, how fast it runs, and how colourful it is.
const MOODS = {
  away: [0, 0, 0],
  idle: [0.05, 0.25, 0.25],
  thinking: [0.3, 1.1, 0.7],
  painting: [0.55, 1.7, 1],
  speaking: [0.8, 2.3, 1],
};
const STRANDS = ['violet', 'sky', 'teal', 'rose', 'amber'];
let mood = MOODS.away, now = [...MOODS.away], phase = 0, last = 0, asleep = false;

function feel(name) {
  mood = MOODS[name] || MOODS.idle;
  busy = !['away', 'idle'].includes(name);
  // Without motion there is no way there, only the mood itself.
  if (still.matches) now = [...mood];
  talk.wake();
}

function wave(time) {
  const elapsed = Math.min(time - last, 60) / 1000;
  last = time;
  follow();
  // While the voice is heard, the line swings with it, whatever else the assistant is doing.
  const aim = saying ? [0.12 + voice.level() * 1.1, 2.3, 1] : live.state === 'on' ? both() : mood;
  now = now.map((value, i) => value + (aim[i] - value) * (1 - Math.exp(-elapsed * (saying || live.state === 'on' ? 14 : 5))));
  phase += elapsed * now[1] * 2.4;
  drawWave();
  // At rest the line hardly moves, so it does not need to be drawn sixty times a second.
  const latest = [...lines.values()].at(-1), waiting = latest?.aloud && !latest.hushed && lit < written.length;
  asleep = live.state !== 'on' && !saying && !waiting && !voice.busy && (still.matches || ((mood === MOODS.away || mood === MOODS.idle) && now.every((value, i) => Math.abs(value - mood[i]) < 0.004)));
  if (!asleep) requestAnimationFrame(wave);
}

/** The line in a live conversation: it swings with whoever speaks, and the voice is the colourful one. */
function both() {
  const { person, voice: other } = live.levels();
  // Whatever in the row of the words shows how loud the person is takes it from there.
  $('composer').style.setProperty('--loud', person.toFixed(2));
  if (other > 0.02) return [0.12 + other * 1.1, 2.3, 1];
  if (person > 0.05) return [0.1 + person, 1.5, 0.35];
  return mood[0] > 0.1 ? mood : [0.1, 0.5, 0.35];
}

function drawWave() {
  const canvas = $('wave'), ctx = canvas.getContext('2d'), pixels = devicePixelRatio || 1;
  const [w, h] = [canvas.clientWidth, canvas.clientHeight];
  if (canvas.width !== Math.round(w * pixels)) Object.assign(canvas, { width: Math.round(w * pixels), height: Math.round(h * pixels) });
  ctx.setTransform(pixels, 0, 0, pixels, 0, 0);
  ctx.clearRect(0, 0, w, h);
  ctx.lineCap = 'round';
  const [swing, , colourful] = now;
  STRANDS.forEach((name, strand) => {
    const own = phase * (1 + strand * 0.13) + strand * 1.7;
    // The swing itself comes and goes, like syllables do.
    const breath = 0.62 + 0.38 * Math.sin(own * 1.9) * Math.sin(phase * 2.7 + strand);
    ctx.beginPath();
    for (let i = 0; i <= 60; i++) {
      const t = i / 60, edge = Math.sin(Math.PI * t) ** 2;
      const y = Math.sin(t * (7 + strand * 1.6) + own) * 0.6 + Math.sin(t * (13 - strand) - own * 1.3) * 0.4;
      ctx.lineTo(t * w, h / 2 + y * edge * breath * swing * h * 0.46);
    }
    const ink = color('ink'), hue = color(name).slice(0, 3).map((v, i) => ink[i] + (v - ink[i]) * colourful);
    const fade = ctx.createLinearGradient(0, 0, w, 0);
    for (const [at, strength] of [[0, 0], [0.25, 1], [0.75, 1], [1, 0]]) fade.addColorStop(at, css([...hue, strength * (0.12 + 0.68 * colourful)]));
    ctx.strokeStyle = fade;
    ctx.lineWidth = 2;
    ctx.stroke();
  });
}
