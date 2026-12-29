// The one place for settings: a sheet that opens from a small dock beside the words, by a glyph, a key or a word.
//
// Other parts add to it and never build chrome of their own:
//   controls.section({ id, title, order, mount, summary })  a part of the sheet; `mount(body, controls)` runs at the first
//                                                           opening and may return `update(state)`; `summary(state)` is
//                                                           the one line that says how things stand while it is folded
//   controls.row({ id, label, detail, run, state, order })  a large row of the Canvas part that does one thing at a click
//   controls.action({ id, label, glyph, run, state, order }) a button in the dock, round unless it says a word
//   controls.field({ kind, label, key, ... })               a row for a section: `choice`, `toggle`, `text` or `info`
//   controls.configure(patch, since)                        asks the server, and resolves with the new settings
//   controls.prefs                                          what only this browser cares about
// The sheet never takes the focus from the words unless the person asks for the keyboard with Ctrl+comma, so dictation
// goes on while it is open. A section may put inputs, areas for text, selects and links of its own into its body; the
// sheet lets the pointer and Tab reach those. What `prefs` keeps is text: compare with `=== 'on'`, never by truth.
//
// The sheet is folded: every part is one row with its name and its line, and one part is open at a time, so that the
// sheet never grows past the window however many parts there are. It opens with all of them folded, or with the one it
// was opened for (`controls.open({ section })`). The arrows go from row to row, from the empty words too.
//
// The sheet holds still: it is as tall open as folded, its rows stand together at the top, and what the open part
// holds stands under the last row and scrolls in itself (see `controls.css`). So no row moves when a part opens or
// folds, whichever was open before: the row that was clicked stays under the pointer, and a second click folds it.

const $ = id => document.getElementById(id);
const sections = [], actions = [], rows = [], followers = new Set(), pending = new Map(), prefWatchers = new Map();
let state = null, link = null, dock = null, sheet = null, scroller = null, opened = false, asked = 0;
/** The part that is open, by its name, and where the rows of the Canvas part go once that is built. */
let unfolded = null, canvasRows = null;
/** When a click of the pointer last opened or folded a part, by the clock of its event, and where the pointer was. */
let moved = -Infinity, movedAt = [0, 0];
/** How long after that, and how near to it, a click is taken for the second of a double one. */
const SETTLE = 500, NEAR = 12;
/** The Canvas part: what this page can do that has no button of its own. */
const CANVAS = 'canvas';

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
const chosen = (option, value) => (option?.applies === 'next-start' && 'next' in option ? option.next : value);

/** What takes the focus for good when it is clicked, and keeps the keys that are pressed in it. */
const edits = node => ['INPUT', 'TEXTAREA', 'SELECT', 'A'].includes(node?.tagName);
/** The sheet's place among what lies over the canvas: Escape closes only the topmost. */
const LAYER = 30;

function build() {
  if (dock) return;
  // The dock stands in the row of the words and takes its room from it, so that it never lies on what is typed.
  dock = $('dock');
  // It says how wide it is, for whatever must keep clear of it and does not stand in its row.
  const measure = () => document.documentElement?.style.setProperty('--dock-width', `${dock.offsetWidth || 0}px`);
  if (globalThis.ResizeObserver) new ResizeObserver(measure).observe(dock);
  // The sheet keeps its round corners while what is in it scrolls.
  scroller = h('div', { class: 'controls-scroll', tabindex: -1 });
  sheet = h('aside', { id: 'controls', role: 'dialog', 'aria-label': 'Settings', 'data-keeps-focus': true }, scroller);
  // A click never takes the focus from the words, in which dictated ones would be lost. A field for text is asked for.
  for (const part of [dock, sheet]) part.addEventListener('mousedown', event => { if (stray(event) || !edits(event.target)) event.preventDefault(); });
  // Keys that are pressed inside mean the sheet, and not the canvas behind it. The microphone's key still works.
  sheet.addEventListener('keydown', event => { if (!(event.ctrlKey && event.code === 'Space')) event.stopPropagation(); });
  sheet.addEventListener('click', event => { if (stray(event)) { event.stopPropagation(); event.preventDefault(); } }, true);
  // A focus that leaves for nowhere goes back to the words.
  sheet.addEventListener('focusout', event => { if (!event.relatedTarget) setTimeout(() => { if (!sheet.contains(document.activeElement)) toWords(); }); });
  document.body.insertBefore(sheet, $('notice'));
  actions.forEach(place);
  measure();
}

/**
 * A click that was not meant for what it lands on. The row that was clicked stays where it is, so the second click of a
 * double one would fold again what the first one opened, and a sheet that closes is seen for a moment longer: there the
 * second click would do something else. Keys are always meant, and so is a click for which the pointer went somewhere
 * else. The press that begins such a click is asked too, since it is what moves the focus.
 */
const stray = event => !opened || (event.detail > 0 && event.timeStamp - moved < SETTLE && Math.hypot((event.clientX ?? 0) - movedAt[0], (event.clientY ?? 0) - movedAt[1]) < NEAR);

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
    const name = `controls-${section.id}`, body = h('div', { class: 'controls-rows', id: name });
    section.line = h('span', { class: 'controls-summary' });
    // The whole row is the target, and a button, so that Enter and Space open and close it.
    section.head = h('button', { type: 'button', class: 'controls-fold', 'aria-controls': name, onclick: event => {
      // A click does not move the focus in here. One that a row had goes along, or Enter would mean a row out of sight.
      if (steps().includes(document.activeElement)) section.head.focus({ preventScroll: true });
      unfold(unfolded === section.id ? null : section.id);
      if (event.detail) { moved = event.timeStamp; movedAt = [event.clientX ?? 0, event.clientY ?? 0]; }
    } }, h('span', { text: section.title }), section.line);
    section.body = body;
    section.element = h('section', { class: 'controls-section', 'data-section': section.id }, h('h2', {}, section.head), body);
    section.update = section.mount(body, controls) || null;
  }
  scroller.replaceChildren(...sections.map(section => section.element));
  fold();
}

/** Shows the one part that is open and folds the others. */
function fold() {
  for (const section of sections) {
    if (!section.element) continue;
    const open = section.id === unfolded;
    section.body.hidden = !open;
    section.head.setAttribute('aria-expanded', String(open));
    section.element.classList.toggle('open', open);
  }
  // Folded, the sheet keeps the room of an open part empty, so that it scrolls no less far and no row moves.
  scroller?.classList.toggle('folded', !sections.some(section => section.element && section.id === unfolded));
}

/** Opens a part, which folds the one that was open, or folds them all. */
function unfold(id) {
  const section = sections.find(one => one.id === id && one.element);
  unfolded = section ? id : null;
  // A focus in what folds away goes to the row of that part, and is not lost.
  const from = sections.find(one => one.element && one.id !== unfolded && one.body.contains(document.activeElement));
  fold();
  from?.head.focus({ preventScroll: true });
  // A part that folds says how it stands now, after what was changed in it.
  if (opened) lines();
  // What opens is read from its beginning. The sheet itself is not scrolled to it: its row stays where it was clicked.
  if (section) section.body.scrollTop = 0;
}

/** The one line of every part, which says how things stand without opening it. */
function lines() {
  for (const section of sections) {
    if (!section.line) continue;
    let line = '';
    // A line that cannot be said stays empty, and the other parts keep theirs.
    try { line = (state && section.summary?.(state)) || ''; } catch { /* empty */ }
    section.line.textContent = line;
  }
}

function show() {
  if (!opened) return;
  if (state) for (const section of sections) section.update?.(state);
  lines();
}

/** What the arrows go through: the row of every part, and in the open Canvas part its rows. */
const steps = () => sections.filter(section => section.element).flatMap(section => [section.head, ...(section.id === CANVAS && unfolded === CANVAS ? rows.filter(row => !row.button.hidden).map(row => row.button) : [])]);

const above = () => [...document.querySelectorAll('[data-layer]')].some(node => Number(node.getAttribute('data-layer')) > LAYER);

function layRows() {
  canvasRows?.replaceChildren(...rows.map(row => row.button));
}

/** What Tab stops at: nothing that is switched off, taken out of the order, or not there to be seen. */
export const STOPS = ['button', 'input:not([type="hidden"])', 'textarea', 'select', 'a[href]'].map(kind => `${kind}:not([disabled]):not([tabindex="-1"])`).join(', ');
const focusable = () => [...sheet.querySelectorAll(STOPS)].filter(node => !node.closest?.('[hidden]'));

/** Dictated words are not sent while the person presses a key of the sheet's in them, as with every other key there. */
const hold = event => { if (event.target === $('words')) link?.hold?.(); };

/**
 * A click anywhere but in a field ends what is typed there: it is asked for, and the words have the focus again. A click
 * outside the sheet takes the focus from whatever of the sheet had it, since the canvas does not take it by itself.
 */
function onPointer(event) {
  const field = document.activeElement, inside = sheet.contains(event.target);
  if (!sheet.contains(field) || (inside && (edits(event.target) || !edits(field)))) return;
  field.blur();
  if (!inside) toWords();
}

function onKey(event) {
  if (event.isComposing) return;
  if ((event.ctrlKey || event.metaKey) && !event.altKey && event.key === ',') {
    hold(event);
    swallow(event);
    if (!event.repeat) opened ? controls.close() : controls.open({ focus: true });
    return;
  }
  if (!opened) return;
  if (event.key === 'Escape') {
    // Something that lies over the sheet, such as a question, closes first.
    if (above()) return;
    hold(event);
    swallow(event);
    controls.close();
  } else if (event.key === 'Tab' && sheet.contains(document.activeElement)) {
    // Elsewhere Tab changes the surface. In here it goes round the controls.
    swallow(event);
    const all = focusable(), active = document.activeElement;
    let at = all.indexOf(active);
    // The arrows may have left the focus on a choice that is not the group's stop: the group is its place then.
    if (at < 0 && active.getAttribute('role') === 'radio') at = all.findIndex(node => node.parentNode === active.parentNode);
    if (at < 0 && event.shiftKey) at = 0;
    (all[(at + (event.shiftKey ? all.length - 1 : 1)) % all.length] || scroller).focus();
  } else if (['ArrowDown', 'ArrowUp'].includes(event.key) && !event.ctrlKey && !event.metaKey && !event.altKey && !event.shiftKey) {
    // From row to row. Inside a part the arrows belong to its controls, and in words that are written to the words. From
    // the empty words they ask for the keyboard in the sheet, beginning at the part that is open.
    const all = steps(), active = document.activeElement, words = $('words'), down = event.key === 'ArrowDown';
    let at = all.indexOf(active);
    if (!all.length || above() || (at < 0 && !(active === words && !words.value))) return;
    swallow(event);
    if (at < 0) {
      const head = sections.find(section => section.id === unfolded)?.head;
      at = head ? all.indexOf(head) + (down ? 0 : 1) : down ? -1 : 0;
    }
    all[(at + (down ? 1 : all.length - 1)) % all.length].focus();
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

  /**
   * For the page itself: `send(message)` returns whether it is on its way, `notice(text, duration)` shows a line, and
   * `hold()` keeps dictated words from being sent by themselves.
   */
  start(given) {
    link = given;
    build();
    addEventListener('keydown', onKey, true);
    addEventListener('pointerdown', onPointer, true);
  },

  /** What the server says. Returns whether the message was about settings. */
  hear(message) {
    if (message.type !== 'settings') return false;
    const waiting = pending.get(message.reply);
    pending.delete(message.reply);
    // A refusal that brings the settings is one of a save that came too late: they are the news it was late for.
    if (message.error && !message.values) {
      waiting?.reject(message.error);
      return true;
    }
    // Answers and news come by two ways, so an older picture can arrive after a newer one of the same run.
    const { run, revision } = message;
    const stale = state && run === state.run && revision < state.revision, same = state && Number.isFinite(revision) && run === state.run && revision === state.revision;
    if (!stale && !same) state = { values: message.values, capabilities: message.capabilities, run, revision };
    // Whoever asked is answered whatever a section or a follower does with the news.
    if (message.error) waiting?.reject(message.error);
    else waiting?.resolve(state);
    // What is known already is not told twice: a change comes both as its answer and as news.
    if (stale || same) return true;
    show();
    for (const follow of followers) follow(state);
    return true;
  },

  /** Follows the settings. Returns what ends that. */
  watch(follow) {
    followers.add(follow);
    return () => followers.delete(follow);
  },

  /**
   * Changes settings on the server; `null` takes one back to its default. Rejects with `{ key, text }`. With `since`,
   * the revision of the settings that a typed text began from, a setting that got another value since is not written
   * over: that rejects with `stale`, and the settings here are the newer ones by then, to merge with and ask again.
   */
  configure(patch, since) {
    return new Promise((resolve, reject) => {
      const id = ++asked;
      if (!link?.send({ type: 'configure', id, patch, ...(since === undefined ? {} : { revision: since }) })) return reject({ key: '', text: 'The canvas is not running.' });
      pending.set(id, { resolve, reject });
      setTimeout(() => { if (pending.delete(id)) reject({ key: '', text: 'The canvas did not answer.' }); }, 8000);
    });
  },

  /**
   * A part of the sheet. `summary(state)` returns the one line that stands in its row while it is folded; `refresh()`
   * asks for it again when it tells of something other than the settings.
   */
  section({ id, title, order = 500, mount, summary = null }) {
    sections.push({ id, title, order, mount, summary });
    sections.sort((a, b) => a.order - b.order || (a.id < b.id ? -1 : 1));
    if (opened) { mountAll(); show(); }
  },

  /**
   * A button in the dock. `glyph` is what stands inside an SVG of 24 by 24, drawn with lines. `state()` may return
   * `{ on, hidden, label, is, says }`, and is asked again by `refresh()`. A button with more than two states names the
   * one it is in with `is`, which the style sheet reads as `data-state`, and may show a short word beside its glyph
   * with `says`.
   */
  action({ id, label, glyph, run, state: tell, order = 500 }) {
    const action = { id, label, glyph, run, order, button: null };
    action.refresh = () => {
      const { on = false, hidden = false, label: now = label, is, says } = tell?.() || {};
      if (!action.button) return;
      action.button.hidden = hidden;
      action.button.classList.toggle('on', on);
      action.button.setAttribute('aria-pressed', String(on));
      action.button.setAttribute('aria-label', now);
      action.button.setAttribute('title', now);
      for (const [name, value] of [['data-state', is], ['data-says', says]]) value ? action.button.setAttribute(name, value) : action.button.removeAttribute(name);
    };
    actions.push(action);
    actions.sort((a, b) => a.order - b.order || (a.id < b.id ? -1 : 1));
    place(action);
    return { refresh: action.refresh };
  },

  /**
   * A row of the Canvas part: something this page does at one click, which has no button of its own. The sheet makes way
   * for what it does, unless `stays`. `state()` may return `{ on, hidden, label, detail }`, and is asked again by
   * `refresh()`. The part is there as soon as it has a row.
   */
  row({ id, label, detail = '', run, state: tell, order = 500, stays = false }) {
    const name = h('span', { text: label }), more = h('small', { text: detail });
    const row = { id, label, order, on: false };
    row.button = h('button', { type: 'button', class: 'controls-act', 'data-row': id, onclick: () => {
      // First out of the way: what a row opens may not open under the sheet.
      if (!stays) controls.close();
      run();
      controls.refresh();
    } }, name, more);
    row.update = () => {
      const { on = false, hidden = false, label: now = label, detail: said = detail } = tell?.() || {};
      row.on = on && !hidden;
      row.button.hidden = hidden;
      row.button.classList.toggle('on', on);
      if (tell) row.button.setAttribute('aria-pressed', String(on));
      name.textContent = row.label = now;
      more.textContent = said;
    };
    row.refresh = () => { row.update(); if (opened) lines(); };
    rows.push(row);
    rows.sort((a, b) => a.order - b.order || (a.id < b.id ? -1 : 1));
    row.update();
    if (rows.length > 1) { layRows(); if (opened) lines(); }
    else {
      controls.section({
        id: CANVAS, title: 'Canvas', order: 300,
        mount(body) { canvasRows = body; layRows(); },
        // What is on, or else what is in there.
        summary: () => {
          const there = rows.filter(one => !one.button.hidden), on = there.filter(one => one.on);
          return (on.length ? on.map(one => `${one.label} on`) : there.map(one => one.label)).join(' · ');
        },
      });
    }
    return { refresh: row.refresh };
  },

  /** Asks every button of the dock, every row and every line of a part again how it looks. */
  refresh() {
    for (const action of actions) action.refresh();
    for (const row of rows) row.update();
    if (opened) lines();
  },

  /**
   * Opens the sheet with every part folded, or with the part `section` open. With `focus` a row gets the keyboard, for
   * whoever opens the sheet by a key. `from` is the click that asked for it, if one did.
   */
  open({ focus = false, section = null, from = null } = {}) {
    build();
    // A row that opens a part puts the sheet under the pointer, as a click on the part's own line puts what it holds.
    if (from?.detail) { moved = from.timeStamp; movedAt = [from.clientX ?? 0, from.clientY ?? 0]; }
    const fresh = !opened;
    opened = true;
    mountAll();
    if (fresh || section !== null) unfold(section);
    // A sheet that opens anew is read from its top. A part that was asked for from elsewhere is brought into view where
    // a low window makes the sheet scroll; a click on a part's own row never scrolls it.
    if (section !== null) sections.find(one => one.id === unfolded)?.body.scrollIntoView?.({ block: 'nearest' });
    else if (fresh) scroller.scrollTop = 0;
    show();
    sheet.classList.add('on');
    sheet.setAttribute('data-layer', LAYER);
    this.refresh();
    // With nothing in it, the sheet itself has the focus, so that Tab is not the canvas's and the arrows scroll.
    if (focus) (sections.find(one => one.id === unfolded)?.head || focusable()[0] || scroller).focus({ preventScroll: true });
  },

  close() {
    if (!opened) return;
    opened = false;
    sheet.classList.remove('on');
    sheet.removeAttribute('data-layer');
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
    let command = '', current, offered = '', disabled = false, control, shown = '', wanted, turn = 0, pointed = false;
    // Only the last change that was asked for may say that it failed: an older answer can come after a newer question.
    const set = value => {
      const mine = ++turn;
      error.textContent = '';
      if (!key) { write(value); return row.show(state); }
      return controls.configure({ [key]: value }).then(() => {}, problem => {
        if (mine !== turn) return;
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
      // Enter, a change and leaving the field all ask for what is typed, and the same text is asked for once. While an
      // answer is awaited, what was asked for last is what counts, so that a correction back to the old value is sent.
      const commit = () => {
        const text = control.value.trim();
        if (text === (wanted ?? (current ?? '').toString())) return;
        wanted = text;
        const asked = set(text || null), mine = turn;
        Promise.resolve(asked).then(() => {
          if (mine !== turn) return;
          wanted = undefined;
          if (state) row.show(state);
        });
      };
      control.addEventListener('change', commit);
      control.addEventListener('blur', () => { commit(); pointed = false; });
      // A press that the sheet turns away brings nobody into the field, so it is asked the same question here.
      control.addEventListener('mousedown', event => { if (!stray(event)) pointed = true; });
      control.addEventListener('keydown', event => {
        if (event.key !== 'Enter' || event.isComposing) return;
        commit();
        // Whoever came with the pointer goes on talking, and whoever came with Tab goes on with Tab.
        if (pointed) control.blur();
      });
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
        // What is being typed stays, whatever news comes in the meantime, and so does what was asked for last while its
        // answer is awaited: the answer to an older change must not put its value back into the field.
        const text = (current ?? '').toString(), typing = document.activeElement === control && (control.value !== shown || error.textContent !== '');
        const awaited = wanted !== undefined && control.value.trim() === wanted;
        if (!typing && !awaited) control.value = text;
        shown = text;
        control.disabled = disabled;
      } else {
        control.textContent = current === null || current === undefined || current === '' ? empty : String(current);
      }
    };
    return row;
  },
};

controls.action({ id: 'settings', label: 'Settings', glyph: SLIDERS, order: 0, run: () => controls.toggle(), state: () => ({ on: opened, label: opened ? 'Close settings' : 'Settings' }) });
