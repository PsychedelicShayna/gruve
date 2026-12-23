// Plays the assistant's voice, and knows at any moment which words are being said.
const RATE = 24000;
/** From the last sound of a sentence to the first of the next, in seconds. Engines leave much more silence than that. */
const PAUSE = 0.32;
const LEAD = 0.15;

let context, out, meter, levels;
let sentences = [], cursor = 0;
/** Letters per second, learned from every finished sentence. */
let pace = 17;
let handlers = { began() {}, blocked() {} };

/** Browsers only let a page make sound once the person has pressed something in it. */
function open() {
  if (!context) {
    context = new AudioContext({ sampleRate: RATE });
    meter = Object.assign(context.createAnalyser(), { fftSize: 512, smoothingTimeConstant: 0 });
    levels = new Float32Array(meter.fftSize);
    meter.connect(context.destination);
    renew();
  }
  if (context.state === 'suspended') context.resume();
}

/** A new way out, so that the old one can fade with all that is still planned on it. */
function renew() {
  out = context.createGain();
  out.connect(meter);
}

export const voice = {
  off: localStorage.getItem('voice') === 'off',

  /** `began()` when a sentence can be heard, and `blocked()` when the browser does not allow sound yet. */
  start(given) {
    handlers = given;
    for (const name of ['keydown', 'pointerdown']) addEventListener(name, open, { capture: true });
  },

  turn(on) {
    this.off = !on;
    localStorage.setItem('voice', on ? 'on' : 'off');
    if (!on) this.hush();
  },

  hear({ is, line, from, to }) {
    if (is === 'hush') return this.hush();
    if (this.off) return;
    if (is === 'begins') {
      if (!context) open();
      // Sound that waits for permission would come out much later, when nobody expects it.
      const silent = context.state !== 'running';
      if (silent) handlers.blocked();
      sentences.push({ line, from, to, silent, start: null, end: 0, loud: 0, whole: false });
    }
    if (is === 'ends' && sentences.length) {
      const last = sentences.at(-1);
      last.whole = true;
      const lasted = last.loud - last.start - LEAD;
      if (lasted > 1) pace = (last.to - last.from) / lasted;
    }
  },

  play(bytes) {
    const sentence = sentences.at(-1);
    if (this.off || !sentence || sentence.silent) return;
    const samples = new Float32Array(bytes);
    if (sentence.start === null) {
      const before = sentences.at(-2);
      const next = before?.loud ? before.loud + PAUSE - LEAD : 0;
      sentence.start = cursor = Math.max(next, context.currentTime + 0.06);
      handlers.began();
    }
    // An engine that falls behind gets a small head start again, so that there is one gap instead of many.
    if (cursor < context.currentTime) cursor = context.currentTime + 0.2;
    const buffer = context.createBuffer(1, samples.length, RATE);
    buffer.copyToChannel(samples, 0);
    const source = Object.assign(context.createBufferSource(), { buffer });
    source.connect(out);
    source.start(cursor);
    const last = samples.findLastIndex(sample => Math.abs(sample) > 0.01);
    if (last >= 0) sentence.loud = cursor + last / RATE;
    cursor += buffer.duration;
    sentence.end = cursor;
  },

  hush() {
    sentences = [];
    cursor = 0;
    if (!context) return;
    // Cutting a wave in the middle would click.
    const old = out;
    old.gain.setTargetAtTime(0, context.currentTime, 0.015);
    setTimeout(() => old.disconnect(), 120);
    renew();
  },

  /** What is being said: the line, and how far into it the voice is. `null` when the voice is silent. */
  now() {
    const time = context?.currentTime;
    // The one before is over as soon as the next one is heard, even if its silence lasts longer.
    while (sentences.length > 1 && (sentences[0].silent || (sentences[1].start !== null && time >= sentences[1].start))) sentences.shift();
    const [sentence] = sentences;
    if (!sentence) return null;
    if (sentence.silent || (sentence.whole && time > Math.max(sentence.loud, sentence.start ?? 0) + PAUSE)) {
      if (sentence.whole) sentences.shift();
      return null;
    }
    if (sentence.start === null) return { line: sentence.line, at: sentence.from, to: sentence.to };
    // Until all of it has arrived, its length is a guess.
    const length = sentence.to - sentence.from;
    const speech = sentence.whole ? sentence.loud - sentence.start - LEAD : Math.max(length / pace, sentence.loud - sentence.start);
    const part = (time - sentence.start - LEAD) / Math.max(speech, 0.1);
    return { line: sentence.line, at: sentence.from + length * Math.min(Math.max(part, 0), 1), to: sentence.to };
  },

  /** How loud the voice is right now, from 0 to 1. */
  level() {
    if (!sentences.length || !meter) return 0;
    meter.getFloatTimeDomainData(levels);
    return Math.min(1, Math.sqrt(levels.reduce((sum, v) => sum + v * v, 0) / levels.length) * 5);
  },
};
