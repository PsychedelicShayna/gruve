// The Model part of the settings: which model answers, how it is served and how long it thinks.
//
// The server knows what runs and what the account offers, and sends it as `models`. A click only wishes; the filled
// choice moves when the server says that the assistant took it, never before.
//   models.now            what answers now: { entry, name, serving, effort, model, label }, or null
//   models.later          whether the summary names the choice for the next start instead
//   models.watch(fn)      follows every `models` message
//   models.choose(wish)   wishes for { entry, serving, effort }, any of them; rejects with a text for the person
import { controls } from './controls.js';

const SERVINGS = [
  { value: 'standard', label: 'Standard' },
  { value: 'fast', label: 'Fast' },
  { value: 'ultra', label: 'Ultra-fast' },
  { value: '900k', label: '900K' },
  { value: 'fast-900k', label: 'Fast 900K' },
];
const EFFORTS = [
  { value: 'off', label: 'Off' },
  { value: 'minimal', label: 'Minimal' },
  { value: 'low', label: 'Low' },
  { value: 'medium', label: 'Medium' },
  { value: 'high', label: 'High' },
  { value: 'xhigh', label: 'Extra high' },
  { value: 'max', label: 'Max' },
];
const named = (all, values) => values.map(value => all.find(one => one.value === value) || { value, label: String(value) });

let state = null, link = null, desk = null, asked = 0, refresh = () => {};
const pending = new Map(), followers = new Set();

/**
 * No assistant can be asked, and a choice is for its next start: the one that is to run has gone, or none is to run
 * and this run saves what is chosen. Where nothing is saved and none is to run, there is nothing to choose.
 */
const away = message => Boolean(message?.away) || (desk?.settings ? desk.settings.values.assistant === null && desk.settings.capabilities.saves !== false : false);

/**
 * What the section shows for a `models` message: the choices of each row, and which of them is filled. Without an
 * assistant the filled ones are what the next start uses. While one is still asked, nothing is offered or filled:
 * what the account has and what runs is not known yet.
 */
export function rows(message) {
  const later = away(message), open = Boolean(message?.known) || later;
  // What runs is filled, and its thinking offered, only with the list: until then the server takes no wish at all.
  const entries = open ? message?.entries || [] : [], chosen = open && (message?.now || (later ? message?.next : null)) || null;
  const family = name => entries.filter(entry => entry.family === name && entry.offered).map(entry => ({ value: entry.key, label: entry.name }));
  const missing = entries.filter(entry => !entry.offered).map(entry => entry.name);
  const servings = entries.find(entry => entry.key === chosen?.entry)?.servings || [];
  return {
    openai: family('openai'),
    claude: family('claude'),
    missing: missing.length ? `Not offered by this account: ${missing.join(', ')}.` : '',
    // A row with nothing to choose is left out.
    servings: servings.some(serving => serving !== 'standard') ? named(SERVINGS, servings) : [],
    efforts: named(EFFORTS, open && (message?.now || later) && message?.efforts || []),
    chosen: { entry: chosen?.entry ?? null, serving: chosen?.serving ?? null, effort: chosen?.effort ?? null },
  };
}

/** The first row in words, and the line under it. `settings` is what the controls know, or null. */
export function told(message, settings) {
  const now = message?.now, next = message?.next;
  const assistant = (settings ? settings.values.assistant !== null : true) && !message?.away, saves = settings?.capabilities.saves ?? true;
  const option = settings?.capabilities.options.model, level = settings?.capabilities.options.thinking;
  if (!now) {
    const lines = [];
    if (!assistant) lines.push(saves ? 'A choice applies at the next start.' : message?.away ? 'A choice applies when the assistant starts again in this run.' : 'Nothing is saved in this run, so there is nothing to choose.');
    if (next) lines.push(`The next start uses ${next.label}.`);
    return { now: assistant ? 'Asking the assistant…' : 'No assistant is running', note: lines.join(' ') };
  }
  const lines = [];
  if (now.entry === null) lines.push(`${now.name} is not on the list. Choosing one of these leaves it.`);
  if (option?.from === 'command-line') lines.push(`Started with ${option.command}. A choice here holds for this run; the next start uses the command line again.`);
  if (level?.from === 'command-line') lines.push(`Started with ${level.command}, which the next start uses again.`);
  if (!saves) lines.push('Not saved: this run keeps no settings.');
  else if (now.family === 'claude' && now.serving === 'fast') lines.push('Fast lasts for this run.');
  return { now: now.label, note: lines.join(' ') };
}

/** One short line for when the sheet shows the section folded: "Sol, fast · max thinking". */
export function summary(message = state) {
  const chosen = message?.now || (away(message) ? message?.next : null);
  if (!chosen) return '';
  const serving = chosen.serving && chosen.serving !== 'standard' ? named(SERVINGS, [chosen.serving])[0].label.toLowerCase() : '';
  const effort = chosen.effort === 'off' ? 'no thinking' : chosen.effort ? `${chosen.effort} thinking` : '';
  return [[chosen.name, serving].filter(Boolean).join(', '), effort].filter(Boolean).join(' · ');
}

export const models = {
  get now() { return state?.now ?? null; },

  /** Whether the line of the part names what the next start uses, and not what answers now. */
  get later() { return !state?.now && away(state); },

  /**
   * For the page itself: `send(message)` returns whether it is on its way, `notice(text, duration)` shows a line. The
   * section goes into `sheet`, which is the settings sheet unless something else is given.
   */
  start({ sheet = controls, ...given }) {
    link = given;
    desk = sheet;
    sheet.section({ id: 'models', title: 'Model', order: 200, summary: () => summary(), mount });
  },

  /** What the server says. Returns whether the message was about models. */
  hear(message) {
    if (message.type !== 'models') return false;
    if ('reply' in message) {
      const waiting = pending.get(message.reply);
      pending.delete(message.reply);
      if (message.error) waiting?.reject(message.error);
      else waiting?.resolve();
      return true;
    }
    state = message;
    refresh();
    // The line of the folded section follows too.
    desk?.refresh?.();
    for (const follow of followers) follow(state);
    if (message.note) link?.notice(message.note, 2500);
    return true;
  },

  /** Follows what the server says about the models. Returns what ends that. */
  watch(follow) {
    followers.add(follow);
    return () => followers.delete(follow);
  },

  choose(wish) {
    return new Promise((resolve, reject) => {
      const id = ++asked;
      if (!link?.send({ type: 'model', id, ...wish })) return reject('The canvas is not running.');
      pending.set(id, { resolve, reject });
      // The assistant may be in the middle of something, and is given up on after half a minute for each command.
      setTimeout(() => { if (pending.delete(id)) reject('The canvas did not answer.'); }, 90000);
    });
  },
};

/** Builds the section out of the sheet's own rows. */
function mount(body, sheet) {
  let shown = rows(null), turn = 0;
  const note = document.createElement('p'), missing = document.createElement('p'), error = document.createElement('p');
  note.className = missing.className = 'controls-note';
  error.className = 'controls-error';
  error.setAttribute('role', 'alert');
  // Only the last wish may say that it failed.
  const wish = change => {
    const mine = ++turn;
    error.textContent = '';
    models.choose(change).then(() => {}, problem => { if (mine === turn) error.textContent = problem; });
  };
  const now = sheet.field({ kind: 'info', label: 'Now', read: () => told(state, sheet.settings).now });
  // Each row keeps its list of choices, and is given other ones by filling that list again.
  const choice = (label, part, pick) => {
    const options = [];
    const row = sheet.field({ kind: 'choice', label, options, read: () => shown.chosen[pick], write: value => wish({ [pick]: value }) });
    return () => {
      options.splice(0, options.length, ...shown[part]);
      row.show(sheet.settings);
      row.hidden = !options.length;
      return row;
    };
  };
  const lists = [choice('OpenAI', 'openai', 'entry'), choice('Claude', 'claude', 'entry'), choice('Speed', 'servings', 'serving'), choice('Thinking', 'efforts', 'effort')];
  const [openai, claude, speed, thinking] = lists.map(list => list());
  body.append(now, note, openai, claude, missing, speed, thinking, error);
  refresh = () => {
    shown = rows(state);
    now.show(sheet.settings);
    note.textContent = told(state, sheet.settings).note;
    missing.textContent = shown.missing;
    lists.forEach(list => list());
  };
  refresh();
  return refresh;
}
