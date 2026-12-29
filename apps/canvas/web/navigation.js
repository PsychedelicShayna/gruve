// Navigation: the way back, and the switcher, which lists where one can go from here: back to where one was, the
// surfaces of this canvas, and the canvases used last. Every row is one large target with a number that can be said
// ("open two") or pressed, so nothing here takes a precise movement.
import { spoken } from './home.js';

/** The switcher is one of the lists that lie over the canvas one at a time, under the settings and under a question. */
const LAYER = 20;
/** Other canvases named in the switcher. All of them are in Home. */
const RECENT = 4;

/**
 * The rows of the switcher, from the last picture of the canvas and the list of canvases as it was fetched. Surfaces
 * are numbered as "go to two" counts them, and the canvases go on from there, so every number is there once.
 */
export function rows({ surfaces = [], shown = [], trail = {}, doc }, canvases = []) {
  const all = [];
  if (trail.back) all.push({ kind: 'back', title: `Back to ${trail.back}`, note: 'say “back”' });
  surfaces.forEach((surface, i) => all.push({ kind: 'surface', n: i + 1, id: surface.id, title: surface.title || 'Untitled', note: surface.module, current: shown.includes(surface.id) }));
  const others = canvases.filter(canvas => canvas.id !== doc && !canvas.problem);
  others.slice(0, RECENT).forEach((canvas, i) => all.push({ kind: 'canvas', n: surfaces.length + i + 1, id: canvas.id, title: canvas.title, note: 'canvas' }));
  if (others.length) all.push({ kind: 'home', title: 'All canvases', note: 'say “home”' });
  return all;
}

/**
 * What a key means here: `toggle`, `back`, `forward`, `hide`, `{ take: row }`, `{ move: 1 | -1 }`, `nothing` for a key
 * that must not reach the canvas behind, or undefined for a key that is not ours. A key that chooses does so only from
 * the empty words. `above` says that something lies over the switcher, and `beside` that another list is up instead.
 */
export function pressed({ key, ctrlKey, metaKey, altKey, shiftKey, isComposing, repeat }, { on, typed, focused = true, above = false, beside = false, rows: list = [], at = -1 }) {
  if (isComposing || above || ctrlKey || metaKey || shiftKey) return undefined;
  const empty = focused && typed === '';
  if (altKey) {
    if (!empty || repeat || (beside && !on)) return undefined;
    return { ArrowLeft: 'back', ArrowRight: 'forward', ArrowDown: 'toggle' }[key];
  }
  if (!on) return undefined;
  if (key === 'Escape') return 'hide';
  if (key === 'ArrowDown' || key === 'ArrowUp') return { move: key === 'ArrowDown' ? 1 : -1 };
  if (!empty) return undefined;
  if (key === 'Enter') return list[at] ? { take: list[at] } : 'nothing';
  if (!/^[1-9]$/.test(key)) return undefined;
  const meant = list.find(row => row.n === Number(key));
  return meant ? { take: meant } : 'nothing';
}

const make = (tag, className, text) => Object.assign(document.createElement(tag), { className: className || '', textContent: text || '' });
const ARROW = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M20 12H5M11 5l-7 7 7 7"/></svg>';
let panel, given = {}, seen = {}, canvases = [], list = [], at = -1, asked = 0;
const others = () => [...document.querySelectorAll('[data-layer]')].filter(element => element !== panel);

async function go(way) {
  const reply = await fetch(`/go/${way}`, { method: 'POST' }).catch(() => undefined);
  if (reply?.ok) return given.left?.();
  const { problem } = await reply?.json().catch(() => ({})) || {};
  given.notice?.(problem || 'The canvas is not running.', 4000);
}

function take(row) {
  navigation.close();
  if (row.kind === 'back') go('back');
  if (row.kind === 'surface') given.show?.(row.id);
  if (row.kind === 'canvas') given.open?.(row.id);
  if (row.kind === 'home') given.home?.();
}

function render() {
  list = rows(seen, canvases);
  at = Math.min(at, list.length - 1);
  const parts = [];
  let section;
  list.forEach((row, i) => {
    const head = { surface: ['On this canvas', 'Say “open two”, or press its number'], canvas: ['Other canvases', ''] }[row.kind];
    if (head && section !== row.kind) {
      const title = make('h3', '', head[0]);
      title.append(make('small', '', head[1]));
      parts.push(title);
    }
    section = row.kind;
    const button = make('button', row.kind);
    button.type = 'button';
    const n = make('span', 'n', row.n ? String(row.n) : '');
    if (row.kind === 'back') n.innerHTML = ARROW;
    button.append(n, make('b', '', row.title), make('small', '', row.note));
    if (row.current) button.setAttribute('aria-current', 'true');
    button.classList.toggle('at', i === at);
    button.setAttribute('aria-label', row.n ? `Open ${row.n}, ${row.title}` : row.title);
    button.addEventListener('click', () => take(row));
    parts.push(button);
  });
  if (!list.length) parts.push(make('p', '', 'Nothing else is open yet.'));
  panel.replaceChildren(...parts);
}

export const navigation = {
  isOpen: false,

  /**
   * What the dock or the sheet needs for a button that opens the switcher. Whoever owns those places it; `state()`
   * says whether there is anywhere to go, and so whether the button is worth showing.
   */
  button: {
    id: 'switcher',
    label: 'Switcher',
    hint: 'Say “switcher”, or press Alt and Down',
    glyph: '<rect x="4" y="4" width="16" height="6" rx="2"/><rect x="4" y="14" width="16" height="6" rx="2"/>',
    order: 110,
    run: () => navigation.toggle(),
    state: () => ({ on: navigation.isOpen, hidden: rows(seen, canvases).length < 2 }),
  },

  /**
   * `show(id)` puts a surface in view, `open(id)` opens a canvas, `home()` shows them all, `notice(text, duration)`
   * tells the person what went wrong, `left()` is called when the view went back or forward, and `wait()` keeps
   * dictated words from being sent by themselves.
   */
  start(callbacks) {
    given = callbacks;
    panel = make('nav');
    panel.id = 'switcher';
    panel.setAttribute('aria-label', 'Switcher');
    // A click here does not take the focus from the words, as on the canvas.
    panel.addEventListener('mousedown', event => event.preventDefault());
    document.getElementById('welcome').before(panel);
    // Before anything else hears the key: Escape here must not stop the assistant as well.
    addEventListener('keydown', event => {
      const words = document.getElementById('words');
      const layers = others().map(element => Number(element.dataset.layer));
      const meant = pressed(event, {
        on: navigation.isOpen, typed: words.value, focused: document.activeElement === words, rows: list, at,
        above: layers.some(layer => layer > LAYER), beside: layers.some(layer => layer === LAYER),
      });
      if (meant === undefined) return;
      event.preventDefault();
      event.stopImmediatePropagation();
      given.wait?.();
      if (meant === 'toggle') navigation.toggle();
      if (meant === 'hide') navigation.close();
      if (meant === 'back' || meant === 'forward') { navigation.close(); go(meant); }
      if (meant.move) { at = (at + meant.move + list.length + (at < 0 && meant.move < 0 ? 1 : 0)) % Math.max(list.length, 1); render(); }
      if (meant.take) take(meant.take);
    }, { capture: true });
    // Another list of this kind takes the place of the switcher.
    if (typeof MutationObserver !== 'undefined') {
      const other = () => { if (navigation.isOpen && others().some(element => Number(element.dataset.layer) === LAYER)) navigation.close(); };
      new MutationObserver(other).observe(document.body, { subtree: true, childList: true, attributes: true, attributeFilter: ['data-layer'] });
    }
  },

  /** Every picture of the canvas comes by here. Going anywhere closes the switcher. */
  stage(message) {
    const moved = seen.doc !== message.doc || String(seen.shown) !== String(message.shown.map(surface => surface.id));
    seen = { doc: message.doc, surfaces: message.surfaces, shown: message.shown.map(surface => surface.id), trail: message.trail || {} };
    if (!navigation.isOpen) return;
    if (moved) navigation.close();
    else render();
  },

  /** "open two" while the switcher shows: the row with that number, as it stands there. Returns whether it was that. */
  said(text) {
    const n = navigation.isOpen ? spoken(text) : undefined;
    if (!n) return false;
    const meant = list.find(row => row.n === n);
    if (meant) take(meant);
    else given.notice?.(`There is no ${n} in the switcher.`, 7000);
    return true;
  },

  /** Shows it at once with what this page knows, and the other canvases as soon as they are listed. */
  open() {
    if (navigation.isOpen) return;
    const mine = ++asked;
    // Whatever list is up makes way. Home does that by itself.
    navigation.isOpen = true;
    canvases = [];
    at = -1;
    render();
    panel.dataset.layer = LAYER;
    panel.classList.add('on');
    panel.scrollTop = 0;
    fetch('/canvases').then(reply => reply.json()).then(found => {
      if (mine !== asked || !navigation.isOpen) return;
      canvases = found.canvases || [];
      render();
    }).catch(() => {});
  },

  close() {
    asked++;
    navigation.isOpen = false;
    panel?.classList.remove('on');
    panel?.removeAttribute('data-layer');
  },

  toggle() {
    if (navigation.isOpen) navigation.close();
    else navigation.open();
  },
};
