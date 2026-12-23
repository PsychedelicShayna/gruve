// The conversation at the bottom of the viewport: what was heard, what is said, a line that shows the assistant's mood,
// and a place for words. That place always has the focus, so typing, pasting and dictation work without a click.
import { color, css } from './palette.js';
import { voice } from './voice.js';

const $ = id => document.getElementById(id);
const still = matchMedia('(prefers-reduced-motion: reduce)');

let handlers;
let fade;
/** The assistant's latest texts by their line. The voice can still be in one while the next is being written. */
const lines = new Map();
let saying = null;

export const talk = {
  typing: false,

  /** `spoken(text, from, to)` when more words have been said, `say(text)`, `escape()`, and `changed()` when `typing` changed. */
  start(given) {
    handlers = given;
    const words = $('words');
    words.addEventListener('input', event => {
      typed(words.value !== '');
      if (dictated(event)) burn();
    });
    words.addEventListener('keydown', event => {
      if (MODIFIERS.includes(event.key)) return;
      snuff();
      if (event.key === 'Enter' && !event.isComposing) send();
      if (event.key === 'Escape') {
        if (words.value === '') handlers.escape();
        words.value = '';
        typed(false);
      }
    });
    const focus = () => words.focus({ preventScroll: true });
    words.addEventListener('blur', () => setTimeout(focus));
    addEventListener('focus', focus);
    focus();
    requestAnimationFrame(wave);
  },

  /** Gives the person more time before dictated words are sent, because they are still doing something. */
  linger() {
    if (fuse) burn();
  },

  /** How much of the window's bottom the conversation takes. Short replies do not change it, so the picture keeps still. */
  height() {
    return Math.max(222, innerHeight - $('heard').getBoundingClientRect().top + 24);
  },

  hear(message) {
    if (message.type === 'mood') feel(message.mood);
    if (message.type === 'heard') {
      show('heard', message.text);
      lines.clear();
      say('');
      $('said').replaceChildren(...[...$('said').children].map(part => Object.assign(part, { textContent: '' })));
    }
    if (message.type === 'say' && message.text.trim()) {
      lines.set(message.line, message.text);
      if (!saying) say(message.text);
      // Long enough to read it twice.
      if (message.done) rest(5000 + message.text.length * 70);
    }
  },

  wake() {
    if (asleep) { asleep = false; requestAnimationFrame(wave); }
  },
};

function send() {
  snuff();
  const words = $('words'), text = words.value.trim();
  words.value = '';
  typed(false);
  if (text) handlers.say(text);
}

// ---------- dictation ----------
// Dictated words are sent by themselves after a moment, so that nobody has to reach for a key. A line that burns down
// shows how long that moment is, and any key stops it, to correct the words first.
const MODIFIERS = ['Shift', 'Control', 'Alt', 'Meta', 'AltGraph'];
let fuse = 0, burst = '', lastInput = 0;

/** Whether words came from a dictation program: all at once, or faster than anyone types, with a space at the end. */
function dictated({ inputType, data, timeStamp }) {
  const quick = timeStamp - lastInput < 30;
  lastInput = timeStamp;
  burst = quick ? burst + (data ?? '') : data ?? '';
  if (!/\S\s$/.test($('words').value)) return false;
  // A key that is held down is quick too, but always the same.
  return inputType === 'insertFromPaste' || new Set(burst).size > 3;
}

function burn() {
  snuff();
  const count = $('words').value.trim().split(/\s+/).length, duration = 500 + Math.min(count * 60, 900);
  $('talk').style.setProperty('--burn', `${duration}ms`);
  // Reading a size makes the browser notice that the animation begins again.
  void $('fuse').offsetWidth;
  $('talk').classList.add('sending');
  fuse = setTimeout(send, duration);
}

function snuff() {
  clearTimeout(fuse);
  fuse = 0;
  $('talk').classList.remove('sending');
}

/** Shows a text of the assistant. With `at`, only the words before that place have been said. */
function say(text, at = text.length) {
  clearTimeout(fade);
  if (text) {
    const [said, ahead] = $('said').children;
    // A word lights up when it begins.
    const cut = at < text.length ? at + text.slice(at).search(/\s|$/) : at;
    if (said.textContent.length === cut && said.textContent + ahead.textContent === text) return;
    // A longer text of the same line goes on, and another line begins anew.
    const before = text.startsWith(said.textContent) ? Math.min(said.textContent.length, cut) : 0;
    if (cut > before) handlers.spoken(text, before, cut);
    const grown = said.textContent.length + ahead.textContent.length !== text.length;
    said.textContent = text.slice(0, cut);
    ahead.textContent = text.slice(cut);
    if (grown) handlers.resized();
  }
  $('said').classList.toggle('on', text !== '');
}

/** Lets the words go after a while. */
function rest(duration) {
  clearTimeout(fade);
  if (!saying) fade = setTimeout(() => ['said', 'heard'].forEach(id => $(id).classList.remove('on')), duration);
}

/** Keeps the words in step with the voice. */
function follow() {
  const now = voice.now(), text = now && lines.get(now.line);
  if (text) say(text, Math.floor(now.at));
  else if (saying) {
    // Whatever was written meanwhile and is not going to be said still has to be seen.
    say([...lines.values()].at(-1) ?? '');
    saying = null;
    rest(5000);
  }
  saying = text ? now : null;
}

function show(id, text) {
  if (text) {
    $(id).textContent = text;
    handlers.resized();
  }
  $(id).classList.toggle('on', text !== '');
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
  talk.wake();
}

function wave(time) {
  const elapsed = Math.min(time - last, 60) / 1000;
  last = time;
  follow();
  // While the voice is heard, the line swings with it, whatever else the assistant is doing.
  const aim = saying ? [0.12 + voice.level() * 1.1, 2.3, 1] : mood;
  now = now.map((value, i) => value + (aim[i] - value) * (1 - Math.exp(-elapsed * (saying ? 14 : 5))));
  phase += elapsed * now[1] * 2.4;
  drawWave();
  // At rest the line hardly moves, so it does not need to be drawn sixty times a second.
  asleep = !saying && (still.matches || ((mood === MOODS.away || mood === MOODS.idle) && now.every((value, i) => Math.abs(value - mood[i]) < 0.004)));
  if (!asleep) requestAnimationFrame(wave);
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
