// The part of the settings about what the assistant knows: the person's standing instructions, which every
// conversation begins with, and a switch for each thing it may learn about its own session.
import { controls } from './controls.js';

const SWITCHES = [
  ['tell_session', 'Its session id'],
  ['tell_context', 'How full its context is'],
  ['tell_transcript', 'Where the transcript is'],
  ['tell_history', 'The conversation, after it had to start again'],
  ['keep_session', 'Keep the assistant\u2019s session'],
];
const PLACEHOLDER = 'What should always hold? For example: When I say tidy, align everything to a grid.';
const LIVE_CALLS = 'NeoPi transcribes live calls either way, in a private temporary file.';
export const LIVE_VOICE = 'The voice of a live call has instructions of its own in NeoPi, and may not follow these.';

const thousands = n => (n >= 1000 ? `${Math.round(n / 1000)}k` : String(n));

/**
 * The line under a switch: what the assistant would be told, as far as the canvas knows it. `session` is what
 * `GET /session/now` gave, or `null` before it has; `values` and `capabilities` are those of the settings.
 */
export function describe(key, session, values = {}, capabilities = {}) {
  const away = values.assistant === null ? 'No assistant is running.' : 'Not known yet.';
  if (key === 'tell_session') return session?.id ? (session.id.length > 13 ? `${session.id.slice(0, 13)}\u2026` : session.id) : away;
  if (key === 'tell_context') {
    const usage = session?.usage;
    if (!usage) return away;
    return Number.isFinite(usage.percent) ? `${Math.round(usage.percent)} % of ${thousands(usage.window)} tokens` : `${thousands(usage.window)} tokens, and how full is not known now`;
  }
  if (key === 'tell_transcript') return session?.file || 'No transcript is written.';
  if (key === 'tell_history') return 'The last 24 things said, kept in memory only.';
  if (key === 'keep_session') {
    const kept = capabilities.saves === false ? 'Nothing is saved in this run.' : values.keep_session ? 'NeoPi writes a transcript into the folder sessions beside the canvas.' : 'Nothing of what is said is written down.';
    return `${kept} ${LIVE_CALLS}`;
  }
  return '';
}

/** The line under the instructions. */
export function status({ saves, saved, problem }) {
  if (problem) return problem;
  if (!saved) return saves ? '' : 'Kept for this run only: nothing is saved.';
  return saves ? 'Saved. The assistant hears of it with your next words.' : 'Kept for this run only. The assistant hears of it with your next words.';
}

const lines = text => (text ? text.split('\n') : []);

const KNOWN = [['tell_session', 'session id'], ['tell_context', 'context'], ['tell_transcript', 'transcript']];

/** The line of the folded part: how many standing lines there are, and what the assistant may learn of its session. */
export function summary({ values = {} } = {}) {
  const count = lines(values.instructions ?? '').filter(line => line.trim()).length;
  // Short, so that the line can be read whole beside the long title of this part.
  const standing = count === 1 ? '1 standing line' : `${count || 'no'} standing lines`;
  const known = KNOWN.filter(([key]) => values[key] === true).map(([, name]) => name);
  return `${standing} \u00b7 ${known.length ? `knows its ${known.join(', ')}` : 'knows nothing of its session'}`;
}

/**
 * What was typed, with what happened to the saved text since the typing began: lines that were added there are added
 * here, and lines that were removed there are left out. So a line that was just remembered or forgotten by voice
 * stays so when the typing is saved. `asked` are the texts of saves that are not answered yet: what they added or
 * removed was the typing's own doing and is not news.
 */
export function merged(base, mine, theirs, asked = []) {
  if (theirs === base) return mine;
  const had = new Set(lines(base)), now = new Set(lines(theirs)), sent = asked.map(text => new Set(lines(text)));
  const kept = lines(mine).filter(line => !line.trim() || !had.has(line) || now.has(line) || sent.some(text => !text.has(line)));
  const have = new Set(kept);
  const added = lines(theirs).filter(line => line.trim() && !had.has(line) && !have.has(line) && !sent.some(text => text.has(line)));
  return [...kept, ...added].join('\n').trim();
}

/**
 * The typing in the area against the saved text. What was typed and is not saved is never written over, whatever
 * has the focus: not by news of the saved text, and not when a save was refused.
 */
export function drafting() {
  // The saved text the area's own began from, the saved text now, and the saves that are not answered yet, the
  // oldest first: their text, and how much news there had been when they were asked for. `known` is the saved text
  // that the area has taken in, which a save that was merged did also when it is refused: a line of it that is
  // gone from the area was taken out there, and one that is forgotten later is not typing.
  let base = '', known = '', latest = '', seen = 0;
  const asked = [];
  const show = value => {
    if (asked.length || value.trim() !== base) return null;
    base = known = latest;
    // A new line that was just begun is typing too.
    const shown = latest + value.slice(value.trimEnd().length);
    return shown === value ? null : shown;
  };
  return {
    /** News of the saved text. Returns what the area shows from now on, or `null` if it keeps what it has. */
    news(text, value) {
      latest = text;
      seen += 1;
      return show(value);
    },
    /** The text to save for what the area has, or `null` if there is nothing new to save. */
    commit(value) {
      const mine = value.trim();
      if (mine === (asked.at(-1)?.text ?? base)) return null;
      const text = merged(known, mine, latest, asked.map(save => save.text));
      known = latest;
      asked.push({ text, seen });
      return text;
    },
    /**
     * The save of `text` was answered. One that worked is what later typing began from, also when a later save is
     * refused. Returns what the area shows from now on, or `null`.
     */
    settled(text, saved, value) {
      const at = asked.findIndex(save => save.text === text);
      if (at < 0) return null;
      if (saved) {
        base = text;
        // The area began from it. Under a later save that is still open, it has taken in more than that.
        known = at === asked.length - 1 ? text : `${known}\n${text}`;
        // Without news since, this is the saved text as far as anyone here knows.
        if (asked[at].seen === seen) latest = text;
      }
      // An older one that is still open was overtaken by this one.
      asked.splice(saved ? 0 : at, saved ? at + 1 : 1);
      return show(value);
    },
  };
}

controls.section({
  id: 'session',
  title: 'What the assistant knows',
  // After the Canvas part: what a person does most comes first.
  order: 400,
  summary,
  mount(body, { field, configure }) {
    const make = (tag, props = {}) => Object.assign(document.createElement(tag), props);
    const area = make('textarea', { className: 'controls-area', placeholder: PLACEHOLDER, spellcheck: false, rows: 5 });
    area.setAttribute('aria-label', 'Standing instructions');
    const told = make('p', { className: 'controls-note' }), live = make('p', { className: 'controls-note', textContent: LIVE_VOICE });
    const label = make('span', { className: 'controls-label', textContent: 'Standing instructions' });
    const block = make('div', { className: 'controls-row' });
    block.append(label, area, told, live);
    const rows = SWITCHES.map(([key, name]) => {
      const row = field({ kind: 'toggle', label: name, key });
      row.about = make('p', { className: 'controls-note' });
      row.classList.add('controls-beside');
      row.append(row.about);
      return [key, row];
    });
    body.append(block, ...rows.map(([, row]) => row));

    let state = null, session = null, saved = false, problem = '', fetched = 0, turn = 0;
    const draft = drafting();
    const tell = () => {
      told.textContent = status({ saves: state?.capabilities.saves ?? false, saved, problem });
      told.classList.toggle('controls-error', Boolean(problem));
      told.classList.toggle('controls-note', !problem);
    };
    // The settings as they are now, and what that means for the area. What was typed and is not saved stays,
    // whatever news comes. A line that was added by voice shows at once otherwise.
    const take = given => {
      if (given === state) return;
      state = given;
      const text = draft.news(given.values.instructions ?? '', area.value);
      if (text !== null) area.value = text;
    };
    const commit = again => {
      const text = draft.commit(area.value);
      if (text === null) return;
      if (text !== area.value.trim()) area.value = text;
      const mine = ++turn;
      const settle = (kept, why) => {
        // An older save counts for what is saved, but only the last one says how the typing fares.
        const shown = draft.settled(text, kept, area.value);
        if (shown !== null) area.value = shown;
        if (mine !== turn) return;
        // Not "Saved" for what was typed since.
        [saved, problem] = [kept && area.value.trim() === (shown ?? text).trim(), why];
        tell();
      };
      // The save names the picture of the settings it was merged with. If a line was added since, by voice or by
      // another canvas, the server keeps that line and refuses; the news of it is here by then, so the typing is
      // merged with it and saved once more.
      const late = refused => refused.stale && again !== true;
      configure({ instructions: text }, state?.revision).then(() => settle(true, ''), refused => {
        settle(false, late(refused) ? '' : refused.text);
        if (!late(refused)) return;
        // A closed sheet is not shown the news, and Escape saves by closing it: so the news is taken from where
        // it is kept.
        if (controls.settings) take(controls.settings);
        commit(true);
      });
    };
    // Enter is a new line here. What is typed is kept when the focus leaves, which Escape and a click elsewhere make
    // it do, and with Ctrl and Enter.
    area.addEventListener('blur', () => commit());
    area.addEventListener('input', () => { saved = false; tell(); });
    area.addEventListener('keydown', event => { if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) { event.preventDefault(); commit(); } });
    const describeAll = () => {
      for (const [key, row] of rows) {
        row.about.textContent = describe(key, session, state.values, state.capabilities);
        if (key !== 'keep_session') continue;
        // It has no option on the command line, so the sheet's own line about one does not apply.
        const hint = row.querySelector('.controls-note');
        if (hint && hint !== row.about && !state.capabilities.saves) hint.textContent = '';
      }
    };
    return given => {
      take(given);
      for (const [, row] of rows) row.show(given);
      tell();
      describeAll();
      if (performance.now() - fetched < 3000 && fetched) return;
      fetched = performance.now();
      fetch('/session/now').then(reply => reply.json()).then(now => { session = now; if (state) describeAll(); }, () => {});
    };
  },
});
