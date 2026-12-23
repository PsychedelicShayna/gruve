// The conversation at the bottom of the viewport: what was heard, what is said, a line that shows the assistant's mood,
// and a place for words. That place always has the focus, so typing, pasting and dictation work without a click.
import { color, css } from './palette.js';

const $ = id => document.getElementById(id);
const still = matchMedia('(prefers-reduced-motion: reduce)');

let handlers;
let fade, busy = false;

export const talk = {
  typing: false,

  /**
   * `say(text)`, which returns whether the words are on their way, `edited()` when the person changes them, `escape(busy)`,
   * and `changed()` when `typing` changed.
   */
  start(given) {
    handlers = given;
    const words = $('words');
    words.addEventListener('input', () => { handlers.edited(); typed(words.value !== ''); });
    words.addEventListener('keydown', event => {
      if (event.key === 'Enter' && !event.isComposing) {
        const text = words.value.trim();
        // Without a connection the words stay, so that nobody has to repeat them.
        if (text && !handlers.say(text)) return;
        words.value = '';
        typed(false);
      }
      if (event.key === 'Escape') {
        // Stopping comes first, and keeps what was dictated in the meantime.
        if (busy || words.value === '') return handlers.escape(busy);
        words.value = '';
        handlers.edited();
        typed(false);
      }
    });
    const focus = () => words.focus({ preventScroll: true });
    words.addEventListener('blur', () => setTimeout(focus));
    addEventListener('focus', focus);
    focus();
    requestAnimationFrame(wave);
  },

  /** How much of the window's bottom the conversation takes. Short replies do not change it, so the picture keeps still. */
  height() {
    return Math.max(222, innerHeight - $('heard').getBoundingClientRect().top + 24);
  },

  hear(message) {
    if (message.type === 'mood') feel(message.mood);
    if (message.type === 'heard') {
      show('heard', message.text);
      show('said', '');
      fadeAfter(10000);
    }
    if (message.type === 'say' && message.text.trim()) {
      show('said', message.text.trim());
      clearTimeout(fade);
      // Long enough to read it twice.
      if (message.done) fadeAfter(5000 + message.text.length * 70);
    }
  },

  /** Puts words back into their place if it is empty. Returns whether it was. */
  takeBack(text) {
    if ($('words').value !== '') return false;
    $('words').value = text;
    typed(true);
    return true;
  },

  /** Draws the line again, in the colours of another theme. */
  recolour() {
    if (asleep) drawWave();
  },
};

function fadeAfter(time) {
  clearTimeout(fade);
  fade = setTimeout(() => ['said', 'heard'].forEach(id => show(id, '')), time);
}

function show(id, text) {
  const line = $(id);
  line.classList.toggle('on', text !== '');
  if (text) {
    line.textContent = text;
    handlers.resized();
  } else {
    // Its room is free again once it has faded out.
    setTimeout(() => {
      if (line.classList.contains('on')) return;
      line.textContent = '';
      handlers.resized();
    }, 500);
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
  if (asleep) { asleep = false; requestAnimationFrame(wave); }
}

function wave(time) {
  const elapsed = Math.min(time - last, 60) / 1000;
  last = time;
  now = now.map((value, i) => value + (mood[i] - value) * (1 - Math.exp(-elapsed * 5)));
  phase += elapsed * now[1] * 2.4;
  drawWave();
  // At rest the line hardly moves, so it does not need to be drawn sixty times a second.
  asleep = still.matches || ((mood === MOODS.away || mood === MOODS.idle) && now.every((value, i) => Math.abs(value - mood[i]) < 0.004));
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
