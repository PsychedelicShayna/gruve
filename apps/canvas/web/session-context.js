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

controls.section({
  id: 'session',
  title: 'What the assistant knows',
  order: 250,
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

    let state = null, session = null, shown = '', saved = false, problem = '', fetched = 0, turn = 0;
    const tell = () => {
      told.textContent = status({ saves: state?.capabilities.saves ?? false, saved, problem });
      told.classList.toggle('controls-error', Boolean(problem));
      told.classList.toggle('controls-note', !problem);
    };
    const commit = () => {
      const text = area.value.trim();
      if (text === shown && !problem) return;
      const mine = ++turn;
      configure({ instructions: text }).then(() => {
        if (mine === turn) [saved, problem] = [true, ''];
        tell();
      }, refused => {
        if (mine === turn) [saved, problem] = [false, refused.text];
        tell();
      });
    };
    // Enter is a new line here. What is typed is kept when the focus leaves, which Escape and a click elsewhere make
    // it do, and with Ctrl and Enter.
    area.addEventListener('blur', commit);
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
      state = given;
      for (const [, row] of rows) row.show(given);
      const text = given.values.instructions ?? '';
      // What is being typed stays, whatever news comes. A line that was added by voice shows at once otherwise.
      if (document.activeElement !== area || area.value.trim() === shown) area.value = text;
      shown = text;
      tell();
      describeAll();
      if (performance.now() - fetched < 3000 && fetched) return;
      fetched = performance.now();
      fetch('/session/now').then(reply => reply.json()).then(now => { session = now; if (state) describeAll(); }, () => {});
    };
  },
});
