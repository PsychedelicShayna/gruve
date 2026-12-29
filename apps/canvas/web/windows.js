// What is this window's own among several: the numbered list it shows, which the server has to know of to hand it a
// spoken number, and a word that every window of this browser may be told, which only the first of them carries out.
// It imports nothing: the page hands it what it needs.

/**
 * What the server is told of the numbered lists of this window: which one shows, and with Home the canvases by their
 * numbers there. They are told as they are shown, so a number means what the person sees.
 */
export function shows({ home, switcher }) {
  if (home?.on) return { type: 'listed', list: 'home', canvases: home.numbered };
  // The canvases as Home showed them last go along, for a new connection: "open canvas two" still counts by them.
  const last = home?.numbered?.length ? { canvases: home.numbered } : {};
  return { type: 'listed', ...(switcher?.isOpen ? { list: 'switcher' } : {}), ...last };
}

/** Tells the server whenever that is something else than it was told last. `send` returns whether it went out. */
export class Lists {
  constructor(send, lists) {
    Object.assign(this, { send, lists, told: undefined });
  }

  /** Something may have come or gone. */
  look() {
    const now = shows(this.lists), text = JSON.stringify(now);
    if (text !== this.told && this.send(now)) this.told = text;
  }

  /** A new connection knows nothing of this window. */
  forget() {
    this.told = undefined;
    this.look();
  }
}

/**
 * Whether the word that the server numbered `at` is carried out here: the first time it is seen in this browser.
 * `store` is where its windows keep things together, and `name` where the last such word stands in it. A copy that
 * comes late would undo what was chosen since. A word without a number came from this window alone.
 */
export function first(store, name, at) {
  if (at === undefined) return true;
  if (Number(store.getItem(name)) >= at) return false;
  store.setItem(name, String(at));
  return true;
}
