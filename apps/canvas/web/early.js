// Preparing early, an experiment: what this viewport tells the canvas about dictated words before it sends them, so that
// the answer can be prepared while they wait. Nothing is reported unless the canvas asked for it when it connected.
//
// The canvas says `{ type: 'early', mode }`, where mode is 'measure' or 'ready'. Then this reports:
//   { type: 'early', is: 'timings', request, bursts: [{ words, gap }], fuse, stopped: [by], continued }
//     once for each request, just before its words are sent. Numbers only, never words. In both modes.
//   { type: 'early', is: 'armed', request, revision, text, pointed, view }
//     when the fuse begins to burn on these words. Only in 'ready'.
//   { type: 'early', is: 'withdrawn', request, revision, by }
//     at once when something stops that fuse: by 'edit', 'key', 'composition', 'tab' or 'gesture'. Only in 'ready'.
// And in 'ready' the words themselves go out as `{ type: 'say', ..., early: { request, revision } }` if they are the
// ones that were armed last. After that nothing more is reported about this request.
//
// A request is everything from the first dictated word until the words are sent. A revision is one burning of the fuse.
//
// With 'measure' no word leaves this file: only how many came, and when.

let given = null;
/** The number of the request that was sent last. */
let requests = 0;
/** The request whose words are still coming, or null: `{ id, revision, words, at, bursts, stopped, continued }`. */
let open = null;
/** The fuse that burns now, or null: `{ text, until, length }`, and `told` if the canvas knows this revision. */
let burning = null;

/** Timers are allowed to be this many milliseconds early. */
const LEEWAY = 5;
const split = text => text.split(/\s+/).filter(Boolean);

export const early = {
  /** 'off' until the canvas says otherwise. */
  mode: 'off',

  /**
   * `send(message)` returns whether it is on its way, and `now()` is `{ pointed, view }` as the person has them.
   * `clock()` is the time in milliseconds, for those who want to turn it themselves.
   */
  start(handlers) {
    given = { clock: () => performance.now(), ...handlers };
  },

  /**
   * What the canvas says about this. It says so once on every connection, so a new connection begins with `{}`: a
   * canvas that does not ask again gets nothing, and one that does knows nothing of a fuse lit before.
   */
  hear(message) {
    this.mode = ['measure', 'ready'].includes(message.mode) ? message.mode : 'off';
    if (this.mode === 'off') open = burning = null;
    else if (burning) burning.told = false;
  },

  /** The fuse begins to burn on `text` and will send it in `fuse` milliseconds. */
  armed(text, fuse) {
    if (this.mode === 'off' || !given) return;
    const at = given.clock(), words = split(text);
    open ??= { id: ++requests, revision: 0, words: [], at, bursts: [], stopped: [], continued: 0 };
    const kept = open.words.findIndex((word, i) => word !== words[i]), same = kept < 0 ? open.words.length : kept;
    // The same words burn again when the person points at something: no new burst, but the canvas has to know.
    if (words.length > same || same < open.words.length) {
      if (same > 0 && same === open.words.length) open.continued++;
      open.bursts.push({ words: Math.max(0, words.length - same), gap: Math.max(0, Math.round(at - open.at)) });
      [open.words, open.at] = [words, at];
    }
    open.revision++;
    burning = { text, until: at + fuse, length: Math.round(fuse), told: false };
    if (this.mode !== 'ready') return;
    const { pointed, view } = given.now();
    burning.told = given.send({ type: 'early', is: 'armed', request: open.id, revision: open.revision, text, pointed, view });
  },

  /** Something stopped the burning fuse, and `by` says what. */
  snuffed(by) {
    if (!open || !burning) return;
    const { told } = burning;
    burning = null;
    open.stopped.push(by);
    if (told && this.mode === 'ready') given.send({ type: 'early', is: 'withdrawn', request: open.id, revision: open.revision, by });
  },

  /** The composer is empty again without anything having been sent: the words of this request are given up. */
  cleared() {
    this.snuffed('edit');
    open = null;
  },

  /**
   * The words carrying `stamp` never left this viewport, which carried them out itself. The canvas, which may have
   * begun on them, hears that they will not come.
   */
  kept(stamp) {
    if (stamp.early && this.mode === 'ready') given.send({ type: 'early', is: 'withdrawn', ...stamp.early, by: 'here' });
  },

  /**
   * The words go out now, as the messages `all` without their type. Returns what every one of them is to carry as
   * well: `{ early: { request, revision } }` if they are the words that were armed last, or nothing.
   */
  sending(all) {
    if (!open) return {};
    const [request, fuse] = [open, burning];
    burning = null;
    // A fuse that has not burned down by now did not send them: a key did.
    const length = fuse && given.clock() >= fuse.until - LEEWAY ? fuse.length : 0;
    const { id, revision, bursts, stopped, continued } = request;
    // Without a connection the words stay where they are, and so does their request.
    if (!given.send({ type: 'early', is: 'timings', request: id, bursts, fuse: length, stopped, continued })) return {};
    open = null;
    const armed = this.mode === 'ready' && fuse?.told && all.length === 1 && all[0].text === fuse.text;
    return armed ? { early: { request: id, revision } } : {};
  },
};
