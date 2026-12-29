// The two models of a live conversation, said in the Voice part of the settings.
//
// In a conversation one model speaks and listens, the live voice, and another does the work: the assistant's model,
// which the Model part chooses. A person who looks for "the model" under Voice finds here which is which, one row that
// leads to the choice, and that the live voice is not chosen from the canvas. Nothing here knows the page: what it
// works with is given to `start`, as in `voice-controls.js`.

/**
 * Which model works and which speaks. `works` is the Model part's own line, empty while nothing is known, and `later`
 * says that it names the choice for the next start, since no assistant runs. With no word from the server (`there` is
 * not so, and nothing is `later`) the line is what was last heard, which is no longer claimed.
 */
export function told({ works = '', phase = 'off', there = true, later = false } = {}) {
  const open = phase === 'ringing' || phase === 'live';
  if (later) return { line: works ? `Works at the next start: ${works}.` : '', detail: works || 'Choose it for the next start', note: '' };
  if (!there) return { line: '', detail: 'Open Model', note: '' };
  const speaks = open ? 'Speaks: the live voice.' : 'Speaks in a conversation: the live voice.';
  return {
    line: `${works ? `Works: ${works}.` : 'Works: the assistant\u2019s model, which it has not named yet.'} ${speaks}`,
    detail: works || 'Choose it',
    note: open
      ? 'The model that works can be changed while you talk: open Model, or say only "use" and its name, as in "use Sol". The conversation stays open. The live voice is a model of its own and cannot be changed during a conversation.'
      : 'The live voice is a model of its own. The canvas does not choose it: the assistant\u2019s live settings do, when a conversation begins.',
  };
}

let given = { controls: null, works: () => '', later: () => false }, again = null;

export const liveModel = {
  /**
   * `controls` is the sheet, and `works()` the line of the Model part: what answers now, in words. `watch(follow)`
   * tells when that line may be another, because the Voice part itself is only told of the conversation.
   */
  start({ watch, ...parts }) {
    given = { ...given, ...parts };
    watch?.(() => again?.());
  },

  /**
   * Puts the line, the row and the note at the end of `body`. Returns what shows them again, given the `phase` of the
   * conversation and whether an assistant is `there`.
   */
  mount(body) {
    const make = (tag, more) => Object.assign(document.createElement(tag), more);
    const line = make('p', { className: 'controls-note' }), note = make('p', { className: 'controls-note' });
    const detail = make('small', {});
    // As large as a row of the Canvas part, and one click: the Model part opens in place of this one.
    const row = make('button', { type: 'button', className: 'controls-act' });
    row.append(make('span', { textContent: 'Model that works' }), detail);
    row.addEventListener('click', event => given.controls.open({ section: 'models', from: event }));
    body.append(line, row, note);
    return ({ phase, there }) => {
      again = () => {
        const says = told({ works: given.works(), later: given.later(), phase, there });
        line.textContent = says.line;
        detail.textContent = says.detail;
        note.textContent = says.note;
      };
      again();
    };
  },
};
