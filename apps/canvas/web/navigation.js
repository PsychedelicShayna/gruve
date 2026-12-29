// Navigation: the way back, and the switcher, which lists where one can go from here: back to where one was, the
// surfaces of this canvas, and the canvases used last. Every row is one large target with a number that can be said
// ("open two") or pressed, so nothing here takes a precise movement.
import { groups, turn, within } from './groups.js';
import { home } from './home.js';

/** The switcher is one of the lists that lie over the canvas one at a time, under the settings and under a question. */
const LAYER = 20;
/** Other canvases named in the switcher. All of them are in Home. */
const RECENT = 4;
const SPOKEN = 'one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty'.split(' ');

/**
 * The rows of the switcher, from the last picture of the canvas and the list of canvases as it was fetched. Surfaces
 * are numbered as "go to two" counts them, and the canvases go on from there, so every number is there once. `every`
 * names all the canvases that were given and not only the ones used last: a group is shown whole.
 */
export function rows({ surfaces = [], shown = [], trail = {}, doc }, canvases = [], every = false) {
  const all = [];
  if (trail.back) all.push({ kind: 'back', title: `Back to ${trail.back}`, note: 'say “back”' });
  surfaces.forEach((surface, i) => all.push({ kind: 'surface', n: i + 1, id: surface.id, title: surface.title || 'Untitled', note: surface.module, current: shown.includes(surface.id) }));
  const others = canvases.filter(canvas => canvas.id !== doc && !canvas.problem);
  (every ? others : others.slice(0, RECENT)).forEach((canvas, i) => all.push({ kind: 'canvas', n: surfaces.length + i + 1, id: canvas.id, title: canvas.title, note: 'canvas' }));
  if (others.length) all.push({ kind: 'home', title: 'All canvases', note: 'say “home”' });
  return all;
}

/**
 * The line of names over the other canvases, which shows one group of them at a time: All, then every group in its
 * stored order, each `{ id, name, on }`, and `on` is the one that is shown. There is no line while there is no group,
 * and none while there is no other canvas (`any`) that it could show.
 */
export function line(known = [], filter = null, any = true) {
  if (!known.length || !any) return [];
  const chosen = known.some(group => group.id === filter) ? filter : null;
  return [{ id: null, name: 'All' }, ...known.map(({ id, name }) => ({ id, name }))].map(name => ({ ...name, on: name.id === chosen }));
}

/**
 * What a key means here: `toggle`, `back`, `forward`, `hide`, `{ take: row }`, `{ move: 1 | -1 }`, `{ turn: 1 | -1 }`
 * to the group beside the one that is shown, `nothing` for a key that must not reach the canvas behind, or undefined
 * for a key that is not ours. A key that chooses does so only from the empty words. `above` says that something lies
 * over the switcher, `beside` that another list is up instead, and `line` that the line of groups is there.
 */
export function pressed({ key, ctrlKey, metaKey, altKey, shiftKey, isComposing, repeat }, { on, typed, focused = true, above = false, beside = false, rows: list = [], at = -1, line: lined = false }) {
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
  if (lined && (key === 'ArrowLeft' || key === 'ArrowRight')) return { turn: key === 'ArrowRight' ? 1 : -1 };
  if (key === 'Enter') return list[at] ? { take: list[at] } : 'nothing';
  if (!/^[1-9]$/.test(key)) return undefined;
  const meant = list.find(row => row.n === Number(key));
  return meant ? { take: meant } : 'nothing';
}

const make = (tag, className, text) => Object.assign(document.createElement(tag), { className: className || '', textContent: text || '' });
const ARROW = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M20 12H5M11 5l-7 7 7 7"/></svg>';
let panel, given = {}, seen = {}, canvases = [], list = [], at = -1, asked = 0, under = [];
/** The groups as they were loaded, the one that is shown (`null` for all canvases), and whether they changed since. */
let known = [], filter = null, stale = false, deaf;
const names = () => line(known, filter, canvases.some(canvas => canvas.id !== seen.doc && !canvas.problem));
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

/** The groups as they are now. A group that is gone is not shown any more: then all canvases are. */
async function regroup(mine) {
  const loaded = await groups.load();
  if (mine !== asked || !navigation.isOpen) return;
  stale = false;
  known = loaded.groups || [];
  if (!known.some(group => group.id === filter)) filter = null;
}

/** Shows one group, or all canvases for `null`. The rows above the canvases stay where they are, with their mark. */
function choose(next) {
  if (covered() || next === filter) return;
  filter = next;
  if (['canvas', 'home'].includes(list[at]?.kind)) at = -1;
  render(true);
  // A change that came while a group was shown was kept back, so that no number changed under the eyes. Now they do.
  if (stale) regroup(asked).then(() => render());
}

function render(turned = false) {
  list = rows(seen, within(canvases, known, filter), filter !== null);
  at = Math.min(at, list.length - 1);
  const parts = [], shown = names();
  let section, marked, chosen, lined = !shown.length;
  const heading = ([text, hint]) => {
    const title = make('h3', '', text);
    title.append(make('small', '', hint));
    parts.push(title);
  };
  // The line of groups stands over the canvases it chooses from, also when the group that is shown has none of them.
  const filters = () => {
    lined = true;
    section = 'canvas';
    heading(['Other canvases', '← → change the group']);
    const strip = make('div', 'filter');
    strip.setAttribute('role', 'group');
    strip.setAttribute('aria-label', 'Canvas groups');
    for (const name of shown) {
      const button = make('button', '', name.name);
      button.type = 'button';
      button.setAttribute('aria-pressed', String(name.on));
      button.addEventListener('click', () => choose(name.id));
      if (name.on) chosen = button;
      strip.append(button);
    }
    parts.push(strip);
    if (!list.some(row => row.kind === 'canvas')) parts.push(make('p', '', 'No other canvas in this group.'));
  };
  list.forEach((row, i) => {
    if (!lined && (row.kind === 'canvas' || row.kind === 'home')) filters();
    const head = { surface: ['On this canvas', 'Say “open two”, or press its number'], canvas: ['Other canvases', ''] }[row.kind];
    if (head && section !== row.kind) heading(head);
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
  if (!lined) filters();
  if (!list.length && !shown.length) parts.push(make('p', '', 'Nothing else is open yet.'));
  panel.replaceChildren(...parts);
  // The row the arrows went to may lie outside what a long list shows, and so may the group they turned to.
  if (turned) chosen?.scrollIntoView?.({ block: 'nearest' });
  else marked?.scrollIntoView?.({ block: 'nearest' });
}

export const navigation = {
  isOpen: false,

  /** The group whose canvases the switcher shows, by its id, or `null` while it shows them all. */
  get filter() {
    return filter;
  },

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
        on: navigation.isOpen, typed: words.value, focused: document.activeElement === words, rows: list, at, line: names().length > 0,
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
      if (meant.turn) choose(turn(known, filter, meant.turn));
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
    known = [];
    filter = null;
    stale = false;
    at = -1;
    render();
    panel.dataset.layer = LAYER;
    panel.classList.add('on');
    panel.scrollTop = 0;
    // The canvases and their groups come up together, so that the rows are numbered once.
    Promise.all([fetch('/go/canvases').then(reply => reply.json()), regroup(mine)]).then(([found]) => {
      if (mine !== asked || !navigation.isOpen) return;
      canvases = found.canvases || [];
      render();
    }).catch(() => {});
    // Groups that change while all canvases are shown change only the line of names. While one group is shown, its
    // rows and their numbers stay as the person sees them, until the line is turned.
    deaf = groups.listen(() => {
      if (filter !== null) stale = true;
      else regroup(mine).then(() => { if (mine === asked && navigation.isOpen) render(); });
    });
  },

  close() {
    asked++;
    deaf?.();
    deaf = undefined;
    filter = null;
    navigation.isOpen = false;
    panel?.classList.remove('on');
    panel?.removeAttribute('data-layer');
  },

  toggle() {
    if (navigation.isOpen) navigation.close();
    else navigation.open();
  },
};
