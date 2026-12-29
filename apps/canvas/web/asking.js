// The one question the canvas may ask: whether the assistant may do something that the person has set to "ask".
// The server writes the question and decides. This only shows it, and carries the answer back.
//
// It can be answered by saying or typing "yes", "always", "no" or "never" as the only words, which the server hears,
// or with one key: Enter for yes, Shift and Enter for always, Escape for no. Words answer only the question that was
// shown when they began, so the page says which one that was.

const ANSWERS = [['once', 'Yes', 'enter'], ['always', 'Always', 'shift enter'], ['no', 'No', 'esc']];
/** A key or a click that was on its way when the question appeared was not meant for it. */
const SETTLED = 600;
/** Above the sheet, Home and the tools: Escape answers this first. */
const LAYER = 40;
/** Between the question and what stands on it. */
const GAP = 12;

let current = null, box = null, watched = false;
/** The question that was shown when the words in the composer began: `null` for none, `undefined` without words. */
let begun;
let send = () => false;

export const asking = {
  get open() { return Boolean(current); },

  /**
   * The person has changed the words to `text`. Dictated words arrive late, so what counts is what was on the screen
   * when the first of them came, and not what is there when they are sent.
   */
  words(text) {
    // Spaces alone are no words: sending them empties the composer without a word about it.
    if (!text.trim()) begun = undefined;
    else if (begun === undefined) begun = current?.id ?? null;
  },

  /**
   * The words in the composer came back from the server. They were said before whatever is shown now, so neither they
   * nor what is added to them answers a question.
   */
  returned() { begun = null; },

  /** The question the words in the composer can answer, if one was shown when they began. */
  get question() { return begun ?? undefined; },

  /** `by` sends a message to the server. */
  hear(message, by) {
    if (message.type !== 'ask') return;
    if (by) send = by;
    // Without a number, whatever is shown goes: a page that is new or has fallen behind is told again what is open.
    if (message.done) { if (message.id === undefined || message.id === current?.id) clear(); } else show(message);
  },

  /**
   * The connection is lost. A server that starts again counts its questions from the beginning, so the number that
   * words began under may then be another question's. The words stay, and answer nothing.
   */
  lost() {
    clear();
    if (begun !== undefined) begun = null;
  },

  /**
   * The answer this key gives, if any. Enter only answers from the empty composer, where it cannot mean "send these
   * words" or belong to a field of something else that is open.
   */
  key(event, composer = document.getElementById('words')) {
    if (!current || event.isComposing || event.repeat) return null;
    if (event.key === 'Escape') return 'no';
    const empty = composer && document.activeElement === composer && composer.value === '';
    if (event.key !== 'Enter' || !empty || !settled()) return null;
    return event.shiftKey ? 'always' : 'once';
  },

  /** A yes counts only for a question that has been there long enough to be read. A no always counts. */
  answer(word) {
    if (!current || (word !== 'no' && word !== 'never' && !settled())) return;
    send({ type: 'permit', do: 'answer', id: current.id, answer: word });
  },
};

function settled() {
  return performance.now() - current.since >= SETTLED;
}

function show({ id, text }) {
  clear();
  current = { id, since: performance.now() };
  const shown = box = document.createElement('div');
  box.id = 'ask';
  box.setAttribute('role', 'alert');
  box.setAttribute('data-layer', LAYER);
  const question = document.createElement('div');
  // Never as markup: the name of a canvas or an address is whatever someone made it.
  question.textContent = text;
  const answers = document.createElement('div');
  for (const [word, label, key] of ANSWERS) {
    const button = document.createElement('button');
    Object.assign(button, { type: 'button', tabIndex: -1, textContent: `${label} · ${key}` });
    // The words keep the focus, so that what is dictated meanwhile is not lost.
    button.addEventListener('mousedown', event => event.preventDefault());
    button.addEventListener('click', () => asking.answer(word));
    answers.append(button);
  }
  box.append(question, answers);
  const talk = document.getElementById('talk');
  talk.prepend(box);
  requestAnimationFrame(() => shown.classList.add('on'));
  // The question moves up and down with what is said under it.
  if (!watched && typeof ResizeObserver === 'function') new ResizeObserver(room).observe(talk);
  watched = true;
  room();
}

function clear() {
  box?.remove();
  current = box = null;
  room();
}

/**
 * Says how far above the bottom of the window the question begins, as `--floor`. The settings sheet stands on that, so
 * that it never lies on the question or on one of its answers.
 */
function room() {
  const root = document.documentElement.style;
  if (box) root.setProperty('--floor', `${Math.ceil(innerHeight - box.getBoundingClientRect().top) + GAP}px`);
  else root.removeProperty('--floor');
}
addEventListener('resize', room);

// Before the composer sees the key, which would stop the assistant on Escape.
addEventListener('keydown', event => {
  const answer = asking.key(event);
  if (!answer) return;
  event.preventDefault();
  event.stopImmediatePropagation();
  asking.answer(answer);
}, true);
