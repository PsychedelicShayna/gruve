// Preparing early, an experiment: what this viewport tells the canvas about dictated words before it sends them, so that
// the answer can be prepared while they wait. Nothing is reported unless the canvas asked for it when it connected.
//
// The canvas says `{ type: 'early', mode }`, where mode is 'measure' or 'ready'. Then this reports:
//   { type: 'early', is: 'timings', request, bursts: [{ words, gap }], fuse, stopped: [by], continued }
//     once for each request, just before its words are sent. Numbers only, never words. In both modes.
//   { type: 'early', is: 'armed', request, revision, text, pointed, view }
//     when the fuse begins to burn on these words. Only in 'ready'.
//   { type: 'early', is: 'withdrawn', request, revision, by }
//     at once when something stops that fuse: by 'edit', 'key', 'composition' or 'tab'. Only in 'ready'.
// And in 'ready' the words themselves go out as `{ type: 'say', ..., early: { request, revision } }` if they are the
// ones that were armed last. After that nothing more is reported about this request.
//
// A request is everything from the first dictated word until the words are sent. A revision is one burning of the fuse.

let given = null;

export const early = {
  /** 'off' until the canvas says otherwise. */
  mode: 'off',

  /** `send(message)` returns whether it is on its way, and `now()` is `{ pointed, view }` as the person has them. */
  start(handlers) {
    given = handlers;
  },

  /** What the canvas says about this. */
  hear(message) {
    this.mode = message.mode || 'off';
  },

  /** The fuse begins to burn on `text` and will send it in `fuse` milliseconds. */
  armed(text, fuse) {
    // skeleton (part page)
    void [given, text, fuse];
  },

  /** Something stopped the burning fuse, and `by` says what. */
  snuffed(by) {
    // skeleton (part page)
    void by;
  },

  /**
   * The words go out now, as the messages `all` without their type. Returns what every one of them is to carry as
   * well: `{ early: { request, revision } }` if they are the words that were armed last, or nothing.
   */
  sending(all) {
    // skeleton (part page)
    void all;
    return {};
  },
};
