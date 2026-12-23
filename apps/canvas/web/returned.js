// Words that the assistant could not take, until the person sends them again. Each sentence stays about what was in view
// and pointed at when it was said, also when several came back and stand in one line.

let parts = [];

export const returned = {
  get any() { return parts.length > 0; },

  get text() { return parts.map(({ text }) => text).join(' '); },

  /** Everything they pointed at. */
  get pointed() { return parts.flatMap(({ pointed }) => pointed); },

  /** Takes `{ text, pointed, view }`. What came from somewhere else than a viewport has no view. */
  add(part) { parts.push(part); },

  /** The person has changed them, or has turned to something else, so they are words like any others. */
  forget() { parts = []; },

  /**
   * What to send for the text that is there now: the sentences that came back as they were, and then what the person has
   * added. `now` is what they see and point at by now, as `{ pointed, view }`.
   */
  again(text, now) {
    const before = this.text;
    if (!this.any || !(text === before || text.startsWith(`${before} `))) return [{ text, ...now }];
    const added = text.slice(before.length).trim();
    return [...parts.map(part => (part.view ? part : { ...now, text: part.text })), ...(added ? [{ text: added, ...now }] : [])];
  },
};
