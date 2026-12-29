// The one place for settings: a sheet that opens from a small dock beside the words, by a glyph, a key or a word.
//
// Other parts add to it and never build chrome of their own:
//   controls.section({ id, title, order, mount })           a part of the sheet; `mount(body, controls)` runs at the first
//                                                           opening and may return `update(state)`
//   controls.action({ id, label, glyph, run, state, order }) a round button in the dock
//   controls.field({ kind, label, key, ... })               a row for a section: `choice`, `toggle`, `text` or `info`
//   controls.configure(patch)                               asks the server, and resolves with the new settings
//   controls.prefs                                          what only this browser cares about
// The sheet never takes the focus from the words unless the person asks for the keyboard with Ctrl+comma, so dictation
// goes on while it is open.

const $ = id => document.getElementById(id);
const sections = [], actions = [], followers = new Set(), pending = new Map(), prefWatchers = new Map();
let state = null, link = null, dock = null, sheet = null, scroller = null, opened = false, asked = 0;

/** Three sliders, drawn like the microphone. */
const SLIDERS = '<path d="M4 7h9M17 7h3M4 12h3M11 12h9M4 17h11M19 17h1"/><circle cx="15" cy="7" r="2"/><circle cx="9" cy="12" r="2"/><circle cx="17" cy="17" r="2"/>';

function h(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [name, value] of Object.entries(props)) {
    if (name === 'text') node.textContent = value;
    else if (name.startsWith('on')) node.addEventListener(name.slice(2), value);
    else if (value !== false && value != null) node.setAttribute(name, value === true ? '' : String(value));
  }
  node.append(...children);
  return node;
}

/** A value in words. */
export const worded = value => (value === null || value === undefined || value === '' ? 'none' : String(value));

/**
 * The line under a setting: when a change of it counts, and what runs instead in the meantime. `option` is what the
 * server says about the setting, `value` what runs now, and `saves` whether this run keeps settings at all.
 */
export function note(option, value, saves) {
  if (!option || option.applies === 'fixed') return '';
  const live = option.applies === 'live';
  if (option.from === 'command-line') {
    return live
      ? 'Set on the command line for this run. A change here applies at once.'
      : saves
        ? `Set on the command line for this run: ${worded(value)}. Your choice applies from the next start without it.`
        : `Set on the command line for this run: ${worded(value)}.`;
  }
  if (live) return '';
  if (!saves) return 'Nothing is saved in this run, so this is set on the command line.';
  return 'next' in option ? `Running now: ${worded(value)}.` : '';
}

/** A word or two beside the name of a setting whose change does not count at once. */
export const when = option => (option?.applies === 'next-start' ? 'next start' : '');

/** What the person has chosen, which for a setting of the next start is not what runs. */
const chosen = (option, value) => (option && 'next' in option ? option.next : value);

function build() {
  if (dock) return;
  dock = h('div', { id: 'dock' });
  // The sheet keeps its round corners while what is in it scrolls.
  scroller = h('div', { class: 'controls-scroll' });
  sheet = h('aside', { id: 'controls', role: 'dialog', 'aria-label': 'Settings', 'data-keeps-focus': true }, scroller);
  // A click never takes the focus from the words, in which dictated ones would be lost. A field for text is asked for.
  for (const part of [dock, sheet]) part.addEventListener('mousedown', event => { if (event.target.tagName !== 'INPUT') event.preventDefault(); });
  // Keys that are pressed inside mean the sheet, and not the canvas behind it. The microphone's key still works.
  sheet.addEventListener('keydown', event => { if (!(event.ctrlKey && event.code === 'Space')) event.stopPropagation(); });
  // A focus that leaves for nowhere goes back to the words.
  sheet.addEventListener('focusout', event => { if (!event.relatedTarget) setTimeout(() => { if (!sheet.contains(document.activeElement)) toWords(); }); });
  const notice = $('notice');
  for (const part of [dock, sheet]) document.body.insertBefore(part, notice);
  actions.forEach(place);
}

const toWords = () => { if (!document.activeElement?.closest?.('[data-keeps-focus]')) $('words')?.focus({ preventScroll: true }); };

function place(action) {
  if (!dock) return;
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('aria-hidden', 'true');
  svg.innerHTML = action.glyph;
  action.button = h('button', { type: 'button', class: 'dock-button', 'data-action': action.id, onclick: () => action.run() }, svg);
  dock.replaceChildren(...actions.filter(a => a.button).map(a => a.button));
  action.refresh();
}

function mountAll() {
  for (const section of sections) {
    if (section.element) continue;
    const body = h('div', { class: 'controls-rows' });
    section.element = h('section', { class: 'controls-section', 'data-section': section.id }, h('h2', { text: section.title }), body);
    section.update = section.mount(body, controls) || null;
  }
  scroller.replaceChildren(...sections.map(section => section.element));
}

function show() {
  if (!opened || !state) return;
  for (const section of sections) section.update?.(state);
}

const focusable = () => [...sheet.querySelectorAll('button:not([disabled]):not([tabindex="-1"]), input:not([disabled])')];

function onKey(event) {
  if ((event.ctrlKey || event.metaKey) && !event.altKey && event.key === ',') {
    swallow(event);
    if (!event.repeat) opened ? controls.close() : controls.open({ focus: true });
    return;
  }
  if (!opened || event.isComposing) return;
  if (event.key === 'Escape') {
    swallow(event);
    controls.close();
  } else if (event.key === 'Tab' && sheet.contains(document.activeElement)) {
    // Elsewhere Tab changes the surface. In here it goes round the controls.
    swallow(event);
    const all = focusable(), at = all.indexOf(document.activeElement);
    all[(at + (event.shiftKey ? all.length - 1 : 1)) % all.length]?.focus();
  }
}

function swallow(event) {
  event.preventDefault();
  event.stopImmediatePropagation();
}

export const controls = {
  /** `{ values, capabilities }` as the server sent them last, or `null` before it has. */
  get settings() { return state; },
  get isOpen() { return opened; },

  /** For the page itself: `send(message)` returns whether it is on its way, `notice(text, duration)` shows a line. */
  start(given) {
    link = given;
    build();
    addEventListener('keydown', onKey, true);
  },

  /** What the server says. Returns whether the message was about settings. */
  hear(message) {
    if (message.type !== 'settings') return false;
    const waiting = pending.get(message.reply);
    pending.delete(message.reply);
    if (message.error) {
      waiting?.reject(message.error);
      return true;
    }
    state = { values: message.values, capabilities: message.capabilities };
    show();
    for (const follow of followers) follow(state);
    waiting?.resolve(state);
    return true;
  },

  /** Follows the settings. Returns what ends that. */
  watch(follow) {
    followers.add(follow);
    return () => followers.delete(follow);
  },

  /** Changes settings on the server; `null` takes one back to its default. Rejects with `{ key, text }`. */
  configure(patch) {
    return new Promise((resolve, reject) => {
      const id = ++asked;
      if (!link?.send({ type: 'configure', id, patch })) return reject({ key: '', text: 'The canvas is not running.' });
      pending.set(id, { resolve, reject });
      setTimeout(() => { if (pending.delete(id)) reject({ key: '', text: 'The canvas did not answer.' }); }, 8000);
    });
  },

  section({ id, title, order = 500, mount }) {
    sections.push({ id, title, order, mount });
    sections.sort((a, b) => a.order - b.order || (a.id < b.id ? -1 : 1));
    if (opened) { mountAll(); show(); }
  },

  /**
   * A button in the dock. `glyph` is what stands inside an SVG of 24 by 24, drawn with lines. `state()` may return
   * `{ on, hidden, label }`, and is asked again by `refresh()`.
   */
  action({ id, label, glyph, run, state: tell, order = 500 }) {
    const action = { id, label, glyph, run, order, button: null };
    action.refresh = () => {
      const { on = false, hidden = false, label: now = label } = tell?.() || {};
      if (!action.button) return;
      action.button.hidden = hidden;
      action.button.classList.toggle('on', on);
      action.button.setAttribute('aria-pressed', String(on));
      action.button.setAttribute('aria-label', now);
      action.button.setAttribute('title', now);
    };
    actions.push(action);
    actions.sort((a, b) => a.order - b.order || (a.id < b.id ? -1 : 1));
    place(action);
    return { refresh: action.refresh };
  },

  /** Asks every button of the dock again how it looks. */
  refresh() {
    for (const action of actions) action.refresh();
  },

  /** With `focus` the first control gets it, for whoever opens the sheet by a key. */
  open({ focus = false } = {}) {
    build();
    opened = true;
    mountAll();
    show();
    sheet.classList.add('on');
    this.refresh();
    if (focus) focusable()[0]?.focus({ preventScroll: true });
  },

  close() {
    if (!opened) return;
    opened = false;
    sheet.classList.remove('on');
    this.refresh();
    if (sheet.contains(document.activeElement)) document.activeElement.blur?.();
    toWords();
  },

  toggle() {
    opened ? this.close() : this.open();
  },

  /** What only this browser cares about. It stays in the page, under the plain name. */
  prefs: {
    get: (key, fallback = null) => localStorage.getItem(key) ?? fallback,
    set(key, value) {
      if (value === null || value === undefined) localStorage.removeItem?.(key);
      else localStorage.setItem(key, String(value));
      for (const follow of prefWatchers.get(key) || []) follow(value);
    },
    watch(key, follow) {
      prefWatchers.set(key, [...(prefWatchers.get(key) || []), follow]);
    },
  },

  /**
   * A row of a section. With `key` it shows that setting of the server, changes it, and says when the change counts.
   * With `read()` and `write(value)` it serves something of the page's own. `options` are `{ value, label }`; for a
   * setting they name the choices the server gives. `empty` stands for no value.
   */
  field({ kind, label, key, options = [], read, write, placeholder = '', empty = 'None' }) {
    const hint = h('p', { class: 'controls-note' }), error = h('p', { class: 'controls-error', role: 'alert' });
    // Copying a command line is for the pointer. The keyboard goes from setting to setting without a stop in between.
    const chip = h('button', { type: 'button', class: 'controls-chip', hidden: true, tabindex: -1, title: 'Copy the command line' });
    const applies = h('small');
    const row = h('div', { class: 'controls-row', 'data-key': key || label }, h('span', { class: 'controls-label' }, h('span', { text: label }), applies));
    let command = '', current, offered = '', disabled = false, control;
    const set = value => {
      error.textContent = '';
      if (!key) { write(value); return row.show(state); }
      controls.configure({ [key]: value }).then(() => {}, problem => {
        error.textContent = problem.text;
        if (state) row.show(state);
      });
    };
    chip.addEventListener('click', () => {
      const copied = navigator.clipboard?.writeText(command);
      (copied || Promise.reject()).then(() => link?.notice('Copied', 1500), () => link?.notice(command, 7000));
    });
    if (kind === 'choice') {
      control = h('div', { class: 'controls-pills', role: 'radiogroup', 'aria-label': label });
      // One stop for Tab, and the arrows go from choice to choice, as in every group of this kind.
      control.addEventListener('keydown', event => {
        const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[event.key];
        const all = [...control.children], at = all.indexOf(document.activeElement);
        if (!step || at < 0) return;
        event.preventDefault();
        all[(at + step + all.length) % all.length].focus();
      });
    } else if (kind === 'toggle') {
      control = h('button', { type: 'button', class: 'controls-switch', role: 'switch', 'aria-label': label, onclick: () => set(!current) }, h('i'));
    } else if (kind === 'text') {
      control = h('input', { class: 'controls-text', autocomplete: 'off', spellcheck: 'false', 'aria-label': label, placeholder });
      const commit = () => { if (control.value.trim() !== (current ?? '').toString()) set(control.value.trim() || null); };
      control.addEventListener('change', commit);
      control.addEventListener('keydown', event => { if (event.key === 'Enter' && !event.isComposing) commit(); });
    } else {
      control = h('span', { class: 'controls-value' });
    }
    // The chip stands beside the name, and comes last for the keyboard.
    row.append(control, hint, error, chip);

    const pills = choices => {
      const named = choices.map(value => options.find(option => option.value === value) || { value, label: String(value) });
      offered = JSON.stringify(choices);
      control.replaceChildren(...named.map(({ value, label: name }) => h('button', { type: 'button', class: 'controls-pill', role: 'radio', 'data-value': String(value), text: name, onclick: () => set(value) })));
    };

    /** Shows what the settings say now. The server is the only truth, so nothing is shown before it has answered. */
    row.show = given => {
      const option = key ? given?.capabilities.options[key] : null;
      row.hidden = Boolean(key && !option);
      if (row.hidden) return;
      const saves = given?.capabilities.saves ?? false;
      current = key ? chosen(option, given.values[key]) : read();
      disabled = Boolean(key) && (option.applies === 'fixed' || (option.applies === 'next-start' && !saves));
      if (key) {
        hint.textContent = note(option, given.values[key], saves);
        applies.textContent = when(option);
        command = option.command;
        chip.textContent = option.flag;
        chip.hidden = option.applies === 'live';
      }
      if (kind === 'choice') {
        const choices = key && option.choices ? option.choices : options.map(o => o.value);
        if (JSON.stringify(choices) !== offered) pills(choices);
        const any = choices.includes(current);
        [...control.children].forEach((pill, i) => {
          const on = choices[i] === current;
          pill.setAttribute('aria-checked', String(on));
          pill.setAttribute('tabindex', on || (!any && i === 0) ? '0' : '-1');
          pill.disabled = disabled;
        });
      } else if (kind === 'toggle') {
        control.setAttribute('aria-checked', String(Boolean(current)));
        control.disabled = disabled;
      } else if (kind === 'text') {
        if (document.activeElement !== control || error.textContent === '') control.value = current ?? '';
        control.disabled = disabled;
      } else {
        control.textContent = current === null || current === undefined || current === '' ? empty : String(current);
      }
    };
    return row;
  },
};

controls.action({ id: 'settings', label: 'Settings', glyph: SLIDERS, order: 0, run: () => controls.toggle(), state: () => ({ on: opened, label: opened ? 'Close settings' : 'Settings' }) });
