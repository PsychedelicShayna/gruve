// The live conversation as a button of the dock, and the part of the settings that is about voice.
//
// The button starts a conversation and hangs it up, and says at any moment which of four things is the case: nothing is
// open (`off`), the assistant is being reached (`ringing`), the microphone is open (`live`), or a conversation is just
// over (`ended`). Nothing here knows the page: what it works with is given to `start`, as `live.js` and `voice.js` are.

/** The microphone, drawn like the other glyphs of the dock. */
const MICROPHONE = '<rect x="9" y="3" width="6" height="11" rx="3" fill="currentColor" stroke="none"/><path d="M5.5 11.5a6.5 6.5 0 0 0 13 0M12 18v3"/>';
/** How long the button says that a conversation is over, in milliseconds. */
export const LINGERS = 2600;

/** Where the button is after `live.state` became `state`. An end shows until `rested` says that it has been seen. */
export function next(before, state) {
  if (state === 'calling') return 'ringing';
  if (state === 'on') return 'live';
  return before === 'off' ? 'off' : 'ended';
}

/** How the button looks: what the dock is told. Its name is what can be said to get the same. */
export function look(phase, there) {
  const open = phase === 'ringing' || phase === 'live';
  return {
    hidden: !there,
    on: open,
    is: phase,
    label: open ? 'Hang up' : 'Talk to me',
    // A button that is not there says nothing: a word would lay it out again.
    says: there ? { off: '', ringing: 'Connecting', live: 'Listening', ended: 'Ended' }[phase] : '',
  };
}

/** The engine that reads answers aloud, in a word, or nothing when none runs. */
export const engine = values => (!values?.voice || values.voice === 'off' ? '' : values.voice === 'phonon' ? 'Phonon' : String(values.voice));

/** The conversation in a few words, for the sheet. */
export function conversation(phase, there) {
  if (!there) return 'There is no assistant to talk to.';
  return {
    off: 'Say "talk to me" or press Ctrl+Space, and say "hang up" to end it.',
    ringing: 'Reaching the live voice…',
    live: 'The microphone is open. Say "hang up" or press Ctrl+Space to close it.',
    ended: 'The conversation is over, and the microphone is closed.',
  }[phase];
}

/** One line for the folded sheet: who reads, and whether somebody listens. */
export function summary({ reader, aloud, phase }) {
  const read = !reader ? 'Answers are only written' : aloud ? `Read aloud by ${reader}` : 'Reading aloud is off';
  return `${read} · ${{ off: 'no conversation', ringing: 'connecting', live: 'conversation open', ended: 'conversation ended' }[phase]}`;
}

let phase = 'off', timer = 0, button = null, redraw = null;
let given = { controls: null, live: null, voice: null, later: (act, after) => setTimeout(act, after) };

function show() {
  button?.refresh();
  redraw?.();
}

export const voiceControls = {
  /** `off`, `ringing`, `live` or `ended`. */
  get phase() { return phase; },

  /**
   * `controls` gets the button and the section, `live` is the conversation and `voice` what reads aloud. `later(act,
   * after)` is the clock. `worker.mount(body)` may add to the section what it says about the model that works, and
   * `numbers.mount(body, { field })` the row that says when the numbers of the things show.
   */
  start(parts) {
    given = { ...given, ...parts };
    const { controls, live, voice } = given;
    // The last of the dock, so that the word it shows moves no other button.
    button = controls.action({ id: 'call', label: 'Talk to me', glyph: MICROPHONE, order: 900, run: () => live.toggle(), state: () => look(phase, live.there) });
    const now = () => ({ reader: engine(controls.settings?.values), aloud: !voice.off, phase });
    controls.section({
      id: 'voice',
      title: 'Voice',
      order: 100,
      summary: () => summary(now()),
      mount(body, { field }) {
        const aloud = field({ kind: 'toggle', label: 'Read answers aloud', read: () => Boolean(now().reader) && !voice.off, write: on => voice.turn(on) });
        const reader = field({ kind: 'info', label: 'Read by', read: () => engine(controls.settings?.values), empty: 'No engine' });
        const talk = field({
          kind: 'choice',
          label: 'Live conversation',
          options: [{ value: 'off', label: 'Off' }, { value: 'on', label: 'Open' }],
          read: () => (live.state === 'off' ? 'off' : 'on'),
          write: to => (to === 'on' ? live.call() : live.hangUp()),
        });
        const [unread, said] = [0, 1].map(() => Object.assign(document.createElement('p'), { className: 'controls-note' }));
        body.append(aloud, reader, unread, talk, said);
        // When the numbers show, which are there to be said: see `numbers.js`.
        const counted = given.numbers?.mount(body, { field });
        // Which model works and which speaks: see `live-model.js`.
        const worker = given.worker?.mount(body);
        redraw = () => {
          for (const row of [aloud, reader, talk]) row.show(controls.settings);
          const { reader: name } = now();
          // Without an engine there is nothing to switch, and without an assistant nobody to talk to.
          for (const control of aloud.querySelectorAll('button')) control.disabled = !name;
          for (const control of talk.querySelectorAll('button')) control.disabled = !live.there;
          unread.textContent = name ? '' : 'No engine runs, so answers are only written. Voice under Runtime sets one.';
          said.textContent = conversation(phase, live.there);
          counted?.();
          worker?.({ phase, there: live.there });
        };
        // The sheet may be opened before the server has said anything, and asks nobody then: nothing is left to press
        // that there is no engine or no assistant for.
        redraw();
        return redraw;
      },
    });
    // Words switch reading aloud as well, in this window, and the sheet shows what is the case here.
    const turn = voice.turn;
    voice.turn = function (on) { turn.call(this, on); show(); };
  },

  /** The conversation has changed, or whether there can be one. */
  changed() {
    const { live, later } = given;
    const to = next(phase, live.state);
    if (to === 'ended' && phase !== 'ended') {
      const mine = ++timer;
      later(() => { if (mine === timer) this.rested(); }, LINGERS);
    }
    if (to !== 'ended') timer++;
    phase = to;
    show();
  },

  /** That a conversation is over has been said for long enough. */
  rested() {
    if (phase !== 'ended') return;
    phase = 'off';
    show();
  },
};
