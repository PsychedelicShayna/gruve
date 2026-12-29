// The one question the canvas may ask: whether the assistant may do something that the person has set to "ask".
// The server writes the question and decides. This only shows it, and carries the answer back.
//
// It can be answered by saying or typing "yes", "always", "no" or "never" as the only words, which the server hears,
// or with one key: Enter for yes, Shift and Enter for always, Escape for no.

const ANSWERS = [['once', 'Yes', 'enter'], ['always', 'Always', 'shift enter'], ['no', 'No', 'esc']];
/** A key that was on its way when the question appeared was not meant for it. */
const SETTLED = 600;

let current = null, box = null;
let send = () => false;

export const asking = {
  get open() { return Boolean(current); },

  /** `by` sends a message to the server. */
  hear(message, by) {
    if (message.type !== 'ask') return;
    if (by) send = by;
    // Without a number, whatever is shown goes: the connection is lost, and it tells again what is open when it is back.
    if (message.done) { if (message.id === undefined || message.id === current?.id) clear(); } else show(message);
  },

  /** The answer this key gives, if any. Enter only answers when it cannot mean "send these words". */
  key(event, composer = document.getElementById('words')?.value ?? '') {
    if (!current || event.isComposing || event.repeat) return null;
    if (event.key === 'Escape') return 'no';
    if (event.key !== 'Enter' || composer !== '' || performance.now() - current.since < SETTLED) return null;
    return event.shiftKey ? 'always' : 'once';
  },

  answer(word) {
    if (current) send({ type: 'permit', do: 'answer', id: current.id, answer: word });
  },
};

function show({ id, text }) {
  clear();
  current = { id, since: performance.now() };
  const shown = box = document.createElement('div');
  box.id = 'ask';
  box.setAttribute('role', 'alert');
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
  document.getElementById('talk').prepend(box);
  requestAnimationFrame(() => shown.classList.add('on'));
}

function clear() {
  box?.remove();
  current = box = null;
}

// Before the composer sees the key, which would stop the assistant on Escape.
addEventListener('keydown', event => {
  const answer = asking.key(event);
  if (!answer) return;
  event.preventDefault();
  event.stopImmediatePropagation();
  asking.answer(answer);
}, true);
