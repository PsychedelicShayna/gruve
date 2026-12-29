// Mutes what is spoken aloud in this window: the voice that reads, and the sound of a live conversation. Nothing else
// changes: the words are still written in their time, a live conversation stays open, and the microphone is not touched.
// That is the difference to the word "mute", which turns the reading voice off and ends a live conversation.
import { controls } from './controls.js';
import { voice } from './voice.js';
import { live } from './live.js';

/** A loudspeaker. Its waves stand for sound, the cross for none; `controls.css` shows the one that is true. */
const GLYPH = '<path d="M4 9.5h3l4.5-4v13l-4.5-4H4z"/><path class="mute-sound" d="M15.5 9a4.2 4.2 0 0 1 0 6M18 6.5a7.8 7.8 0 0 1 0 11"/><path class="mute-none" d="M15.5 9.5l5 5M20.5 9.5l-5 5"/>';

export const mute = {
  on: false,

  set(on) {
    this.on = on;
    controls.prefs.set('mute', on ? 'on' : 'off');
    this.apply();
  },

  toggle() {
    this.set(!this.on);
  },

  /** What was chosen the last time, in this browser. */
  restore() {
    this.on = controls.prefs.get('mute') === 'on';
    this.apply();
  },

  apply() {
    voice.mute(this.on);
    live.mute(this.on);
    button.refresh();
  },

  /** Where nothing can speak there is nothing to mute, and no button. */
  state() {
    return { on: mute.on, hidden: !(voice.there || live.there), label: mute.on ? 'Unmute the voice' : 'Mute the voice' };
  },
};

const button = controls.action({ id: 'mute', label: 'Mute the voice', glyph: GLYPH, order: 200, run: () => mute.toggle(), state: mute.state });
voice.changed = () => button.refresh();
mute.restore();
