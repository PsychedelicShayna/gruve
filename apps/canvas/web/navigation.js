// Navigation: the way back, and the switcher, which lists where one can go from here: back to where one was, the
// surfaces of this canvas, and the canvases used last. Every row is one large target with a number that can be said
// ("open two") or pressed, so nothing here takes a precise movement.
import { home } from './home.js';

/** The switcher is one of the lists that lie over the canvas one at a time, under the settings and under a question. */
const LAYER = 20;
/** Other canvases named in the switcher. All of them are in Home. */
const RECENT = 4;
const SPOKEN = 'one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty'.split(' ');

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
    const meant = { ArrowLeft: 'back', ArrowRight: 'forward', ArrowDown: 'toggle' }[key];
    if (!empty || (beside && !on)) return undefined;
    // A key that is held a little too long goes back once, and the rest of it does not reach the browser's history.
    return meant && repeat ? 'nothing' : meant;
  }
  if (!on) return undefined;
  if (key === 'Escape') return 'hide';
  if (!empty) return undefined;
  if (key === 'ArrowDown' || key === 'ArrowUp') return { move: key === 'ArrowDown' ? 1 : -1 };
  if (key === 'Enter') return list[at] ? { take: list[at] } : 'nothing';
  if (!/^[1-9]$/.test(key)) return undefined;
  const meant = list.find(row => row.n === Number(key));
  return meant ? { take: meant } : 'nothing';
}

const make = (tag, className, text) => Object.assign(document.createElement(tag), { className: className || '', textContent: text || '' });
const ARROW = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M20 12H5M11 5l-7 7 7 7"/></svg>';
let panel, given = {}, seen = {}, canvases = [], list = [], at = -1, asked = 0, under = [];
const others = () => [...document.querySelectorAll('[data-layer]')].filter(element => element !== panel);
const layer = element => Number(element.dataset.layer);
/** Something lies over the switcher, a question or the settings. Then nothing in it is taken, however it is asked. */
const covered = () => others().some(element => layer(element) > LAYER);

async function go(way) {
  const reply = await fetch(`/go/${way}`, { method: 'POST' }).catch(() => undefined);
  if (reply?.ok) return given.left?.();
  const { problem } = await reply?.json().catch(() => ({})) || {};
  given.notice?.(problem || 'The canvas is not running.', 4000);
}

function take(row) {
  if (covered()) return;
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
  let section, marked;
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
    if (i === at) marked = button;
    button.setAttribute('aria-label', row.n ? `Open ${row.n}, ${row.title}` : row.title);
    button.addEventListener('click', () => take(row));
    parts.push(button);
  });
  if (!list.length) parts.push(make('p', '', 'Nothing else is open yet.'));
  panel.replaceChildren(...parts);
  // The row the arrows went to may lie outside what a long list shows.
  marked?.scrollIntoView?.({ block: 'nearest' });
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
      // Only one that opens after the switcher: what was open when it came makes way for it by itself.
      const other = () => {
        const lists = others().filter(element => layer(element) === LAYER);
        under = under.filter(element => lists.includes(element));
        if (navigation.isOpen && lists.some(element => !under.includes(element))) navigation.close();
      };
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

  /**
   * "open two" while the switcher shows: the row with that number, as it stands there. "open canvas four" is the
   * canvas with that number here, and not the fourth of a list that is not showing. Returns whether it was that.
   * The words are read as the server reads them, so that "Please open canvas four." means the same row.
   */
  said(text) {
    if (!navigation.isOpen) return false;
    const words = text.toLowerCase().split(/[^\p{Alphabetic}\p{N}]+/u).filter(word => word && word !== 'please');
    const canvas = words.length === 3 && words[1] === 'canvas';
    if (words[0] !== 'open' || !(canvas || words.length === 2)) return false;
    const word = words.at(-1);
    const n = SPOKEN.indexOf(word) + 1 || (/^\d{1,2}$/.test(word) ? Number(word) : 0);
    if (!n) return false;
    // Under a question or the settings it chooses nothing, and it must not go on to choose from a list out of sight.
    if (covered()) return true;
    const meant = list.find(row => row.n === n && (!canvas || row.kind === 'canvas'));
    if (meant) take(meant);
    else given.notice?.(`There is no ${canvas ? 'canvas ' : ''}${n} in the switcher.`, 7000);
    return true;
  },

  /** Shows it at once with what this page knows, and the other canvases as soon as they are listed. */
  open() {
    if (navigation.isOpen) return;
    const mine = ++asked;
    // Whatever list is up makes way: it sees the switcher come. Home would take it for the one it was opened over.
    // Also one that is still on its way, which would come up over the switcher.
    home.hide();
    under = others().filter(element => layer(element) === LAYER);
    navigation.isOpen = true;
    canvases = [];
    at = -1;
    render();
    panel.dataset.layer = LAYER;
    panel.classList.add('on');
    panel.scrollTop = 0;
    fetch('/go/canvases').then(reply => reply.json()).then(found => {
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
