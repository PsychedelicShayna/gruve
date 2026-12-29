// Plays the assistant's voice, and knows at any moment which words are being said.
const RATE = 24000;
/** From the last sound of a sentence to the first of the next, in seconds. Engines leave much more silence than that. */
const PAUSE = 0.32;
const LEAD = 0.15;

let context, out, meter, levels, gate;
let sentences = [], cursor = 0;
/** Letters per second, learned from every finished sentence. */
let pace = 17;
let handlers = { began() {}, blocked() {}, hushed() {} };
/** The server has a voice, and it is about to say something. */
let there = false, coming = false;
/**
 * How often the person has said something that the server has not dealt with yet, and in how many of these cases it is sure
 * that nothing from before may be heard. Until then the voice holds its breath, and time stands still for it.
 */
let asked = 0, stopped = 0;

/**
 * How much of a sentence has been heard, in seconds of its sound. Gaps between its pieces do not count, nor does silence
 * that no word has followed yet.
 */
function played({ pieces, sound }, time) {
  const piece = pieces.findLast(([at]) => at <= time);
  return piece ? Math.min(piece[1] + Math.min(time - piece[0], piece[2]), sound) : 0;
}

/** Browsers only let a page make sound once the person has pressed something in it. */
function open() {
  if (!context) {
    context = new AudioContext({ sampleRate: RATE });
    meter = Object.assign(context.createAnalyser(), { fftSize: 512, smoothingTimeConstant: 0 });
    levels = new Float32Array(meter.fftSize);
    // The meter stands before the gate: a muted voice still moves, and its words keep their time.
    gate = context.createGain();
    gate.gain.value = voice.muted ? 0 : 1;
    meter.connect(gate);
    gate.connect(context.destination);
    renew();
  }
  if (context.state === 'suspended' && !asked) context.resume();
}

/** A new way out, so that the old one can fade with all that is still planned on it. */
function renew() {
  out = context.createGain();
  out.connect(meter);
}

export const voice = {
  off: localStorage.getItem('voice') === 'off',

  /** Whether what is written is going to be heard as well. */
  get on() {
    return there && !this.off && !(context && context.state !== 'running' && !asked);
  },

  /**
   * `began()` when a sentence can be heard, `blocked()` when the browser does not allow sound yet, and `hushed()` when what
   * is written will not be heard any more.
   */
  start(given) {
    handlers = given;
    for (const name of ['keydown', 'pointerdown']) addEventListener(name, open, { capture: true });
  },

  /** The person does not want to hear it in this window. It goes on speaking all the same, only nobody hears it. */
  muted: false,

  mute(on) {
    this.muted = on;
    gate?.gain.setTargetAtTime(on ? 0 : 1, context.currentTime, 0.015);
  },

  /** Whether the server has a voice at all. `changed()` when that is no longer as it was. */
  get there() {
    return there;
  },

  changed() {},

  turn(on) {
    this.off = !on;
    localStorage.setItem('voice', on ? 'on' : 'off');
    if (!on) this.hush();
  },

  hear({ is, line, from, to, goes }) {
    if (is === 'there') { this.lost(); there = true; this.changed(); }
    if (is === 'hush') return this.hush();
    if (is === 'answer') return this.answered(goes);
    if (is === 'silent') coming = false;
    if (this.off || stopped) return;
    if (is === 'comes') coming = true;
    if (is === 'begins') {
      if (!context) open();
      // Sound that waits for permission would come out much later, when nobody expects it.
      const silent = context.state !== 'running' && !asked;
      // Whoever has muted it expects no sound, and needs no advice on how to get some.
      if (silent && !this.muted) handlers.blocked();
      sentences.push({ line, from, to, silent, start: null, loud: 0, pieces: [], length: 0, sound: 0, said: 0, whole: false });
    }
    if (is === 'ends' && sentences.length) {
      const last = sentences.at(-1);
      last.whole = true;
      const lasted = last.sound - LEAD;
      if (lasted > 1) pace = (last.to - last.from) / lasted;
    }
  },

  play(bytes) {
    const sentence = sentences.at(-1);
    if (this.off || stopped || !sentence || sentence.silent) return;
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
    if (last >= 0) {
      sentence.loud = cursor + last / RATE;
      sentence.sound = sentence.length + last / RATE;
    }
    sentence.pieces.push([cursor, sentence.length, buffer.duration]);
    sentence.length += buffer.duration;
    cursor += buffer.duration;
  },

  /** The person has said something. The server answers whether that ends what is being said. */
  hold() {
    if (!there) return;
    asked++;
    context?.suspend();
  },

  /** The person wants silence, whatever the server is still sending. It is told by someone else and answers as well. */
  stop() {
    this.hold();
    if (there) stopped++;
    this.hush();
  },

  answered(goes) {
    asked = Math.max(0, asked - 1);
    stopped = Math.min(stopped, asked);
    // Whatever has arrived until now is from before.
    if (!goes) this.hush();
    if (!asked) context?.resume();
  },

  /** The server is gone, and with it all that it was going to say or answer. */
  lost() {
    const was = there;
    [there, asked, stopped] = [false, 0, 0];
    if (was) this.changed();
    this.hush();
    context?.resume();
  },

  hush() {
    handlers.hushed();
    sentences = [];
    coming = false;
    cursor = 0;
    if (!context) return;
    // Cutting a wave in the middle would click.
    const old = out;
    old.gain.setTargetAtTime(0, context.currentTime, 0.015);
    setTimeout(() => old.disconnect(), 120);
    renew();
  },

  /** Whether something is being said, or going to be. */
  get busy() {
    return coming || sentences.length > 0;
  },

  /**
   * What is being said: the line, and how far into it the voice is. That never runs ahead of the sound that has arrived,
   * and never goes back. `begun` once any of it is heard. `null` when the voice is silent.
   */
  now() {
    const time = context?.currentTime;
    // The one before is over as soon as the next one is heard, even if its silence lasts longer.
    while (sentences.length > 1 && (sentences[0].silent || (sentences[1].start !== null && time >= sentences[1].start))) sentences.shift();
    const [sentence] = sentences;
    if (!sentence) return null;
    if (sentence.silent || (sentence.whole && time > Math.max(sentence.loud, sentence.start ?? 0) + PAUSE)) {
      if (!sentence.whole) return null;
      sentences.shift();
      // The next one waits for its first sound.
      return sentences.length ? this.now() : null;
    }
    const length = sentence.to - sentence.from;
    if (sentence.start !== null) {
      // Until all of it has arrived, its length is a guess.
      const speech = sentence.whole ? sentence.sound : Math.max(length / pace, sentence.sound);
      sentence.said = Math.max(sentence.said, Math.min(Math.max(played(sentence, time) - LEAD, 0) / Math.max(speech - LEAD, 0.1), 1));
    }
    return { line: sentence.line, at: sentence.from + length * sentence.said, to: sentence.to, begun: sentence.said > 0 };
  },

  /** How loud the voice is right now, from 0 to 1. */
  level() {
    if (!sentences.length || !meter) return 0;
    meter.getFloatTimeDomainData(levels);
    return Math.min(1, Math.sqrt(levels.reduce((sum, v) => sum + v * v, 0) / levels.length) * 5);
  },
};
