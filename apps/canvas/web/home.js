// Home: the place to find a canvas and go on with it. Every canvas has a number that can be said ("open three") or
// pressed, and all of a tile is its target, so nothing here takes a precise movement.
//
// With the experiment of canvas groups (`--groups`), the canvases stand under their groups, and a tile is chosen first:
// a line of large chips then opens it or puts it into a group. Without it, and without any group, Home is as it was.
import { groups, join, rows, step } from './groups.js';
import { preview } from './preview.js';

const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
const two = n => String(n).padStart(2, '0');

/** When a canvas was changed, the way a person would say it. Both are milliseconds. */
export function when(changed, now = Date.now()) {
  const [then, today] = [new Date(changed), new Date(now)];
  const day = date => new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime();
  const days = Math.round((day(today) - day(then)) / 86400000);
  const time = `${two(then.getHours())}:${two(then.getMinutes())}`;
  if (days <= 0) return `today ${time}`;
  if (days === 1) return `yesterday ${time}`;
  const date = `${then.getDate()} ${MONTHS[then.getMonth()]}`;
  return then.getFullYear() === today.getFullYear() ? date : `${date} ${then.getFullYear()}`;
}

/** The line under a title: when it changed and which kinds of surfaces it holds. */
export function line({ changed, kinds = [], problem }, active, now) {
  if (problem) return 'cannot be opened';
  return [when(changed, now), kinds.join(', ') || 'empty', ...(active ? ['open now'] : [])].join(' · ');
}

/**
 * What a key means to Home: `show`, `hide`, `{ open: id }`, `nothing` for a key that must not reach the canvas behind
 * it, or undefined for a key that is not Home's. `typed` is what stands in the words, because a digit there is a word,
 * and `focused` whether the caret is there: a key that chooses does so only from the empty words. `above` says that
 * something lies over Home (a question, the settings), which gets the keys first. `picking` is there only with canvas
 * groups, as `{ rows, at, columns }` for `step`: an arrow then gives `{ pick: place }`, and Enter opens the chosen tile.
 */
export function pressed({ key, ctrlKey, metaKey, altKey, shiftKey, isComposing }, { on, typed, canvases, focused = true, above = false, picking }) {
  if (isComposing || above) return undefined;
  const empty = focused && typed === '';
  const others = metaKey || altKey || shiftKey;
  if (key === 'Home' && empty && !others) return on ? 'nothing' : 'show';
  if (!on) return undefined;
  if (key === 'Escape') return 'hide';
  if (key === 'Tab') return 'nothing';
  // Undoing would change the canvas behind Home, where nobody sees it.
  if ((ctrlKey || metaKey) && !altKey && key.toLowerCase() === 'z' && typed === '') return 'nothing';
  if (!empty || ctrlKey || others) return undefined;
  if (picking) {
    const to = step(picking, key);
    if (to !== undefined) return to < 0 ? 'nothing' : { pick: to };
    const row = key === 'Enter' ? picking.rows[picking.at] : undefined;
    if (row) return row.problem ? 'nothing' : { open: row.id };
  }
  if (!/^[1-9]$/.test(key)) return undefined;
  const meant = canvases.find(canvas => canvas.n === Number(key) && !canvas.problem);
  return meant ? { open: meant.id } : 'nothing';
}

const SPOKEN = 'one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty'.split(' ');
/** The number in "open three", if that is all that was said. It means a canvas only while Home shows the numbers. */
export function spoken(text) {
  const words = text.toLowerCase().split(/[^a-z0-9]+/).filter(word => word && word !== 'please');
  if (words.length !== 2 || words[0] !== 'open') return undefined;
  const n = SPOKEN.indexOf(words[1]) + 1 || (/^[1-9]\d?$/.test(words[1]) ? Number(words[1]) : 0);
  return n || undefined;
}

const NUMBERS = ['one', 'two', 'three', 'four', 'five', 'six', 'seven', 'eight', 'nine'];
/** The example to say, with a number that there is. */
export const hint = (canvases, create) => {
  const most = canvases.filter(canvas => canvas.n).length;
  const open = most ? `“open ${NUMBERS[Math.min(most, 2) - 1]}”` : '';
  return [open, create ? '“new canvas”' : ''].filter(Boolean).join(' or ').replace(/^(?=.)/, 'Say ');
};

const make = (tag, className, text) => Object.assign(document.createElement(tag), { className: className || '', textContent: text || '' });
let layer, tiles, said, notice = () => {}, wait = () => {}, fill = () => false, unheard = () => {};
/** Lists of Home's layer that were open when Home was shown last. */
let under = new WeakSet();
/** Home is one of the lists that lie over the canvas one at a time, under the settings and under a question. */
const LAYER = 20;
const layers = () => [...document.querySelectorAll('[data-layer]')].filter(element => element !== layer);
/** The list as the server gave it out last. Numbers mean places in this one. */
let listed = { canvases: [], create: false };
/** The canvas this page shows, and whether Home came up by itself and nobody has chosen yet. */
let doc, rev, unasked = false;
/** Counts what was asked of Home, so that a list which arrives after Home was closed does not bring it back. */
let asked = 0;
/** The groups as `groups.load()` gave them last. `on` is false without the experiment, and then nothing is chosen. */
let grouping = { on: false, groups: [] };
/** What Home has put into the page for the groups, the tiles in the order of `walk`, and the line of chips. */
let extras = [], shown = [], walk = [], chips;
/** The chosen tile as `{ id, section }` (`section` is the id of its group, or undefined), and its place in `walk`. */
let picked;
const at = () => (picked ? Math.max(walk.findIndex(row => row.id === picked.id && row.key === picked.section), walk.findIndex(row => row.id === picked.id)) : -1);
/**
 * The canvas that goes into the group which the person is naming in the words, the name as it stood there last, and how
 * often the groups were asked.
 */
let pending, named, loads = 0;

async function ask(path, method = 'GET', body) {
  const reply = await fetch(path, { method, body });
  if (!reply.ok) throw new Error(await reply.text());
  return reply.json();
}

function tile(canvas, place) {
  const button = make('button', 'tile');
  button.type = 'button';
  const picture = make('span', 'picture');
  if (canvas.preview?.nodes.length) picture.append(make('canvas'));
  else picture.textContent = canvas.problem ? '' : (canvas.kinds || []).join(' · ');
  const about = make('span', 'about');
  const what = make('span', 'what');
  what.append(make('b', '', canvas.title), make('small', '', line(canvas, canvas.id === listed.active)));
  about.append(make('span', 'n', canvas.problem ? '' : String(canvas.n)), what);
  button.append(picture, about);
  button.classList.toggle('open', canvas.id === listed.active);
  button.disabled = Boolean(canvas.problem);
  button.setAttribute('aria-label', canvas.problem ? `${canvas.title}, cannot be opened` : `Open ${canvas.n}, ${canvas.title}`);
  // With groups the first click chooses the tile, so that its chips can be reached, and the second one opens it.
  button.addEventListener('click', () => (grouping.on && at() !== place ? pick(place) : home.open(canvas.id)));
  shown.push({ button, canvas });
  return button;
}

function chip(text, className, label, act) {
  const button = make('button', className, text);
  button.type = 'button';
  if (label) button.setAttribute('aria-label', label);
  button.addEventListener('click', act);
  return button;
}

/** Marks the chosen tile and gives it its line of chips: open it, one chip for every group, and a new group. */
function mark() {
  const place = at();
  if (grouping.on) shown.forEach(({ button }, i) => button.classList.toggle('picked', i === place));
  chips?.remove();
  chips = undefined;
  if (place < 0) return;
  const { canvas } = shown[place];
  chips = make('div', 'chips');
  chips.setAttribute('aria-label', `Canvas ${canvas.title}`);
  if (!canvas.problem) chips.append(chip('Open', 'chip', `Open ${canvas.title}`, () => home.open(canvas.id)));
  for (const group of grouping.groups) {
    const inside = group.canvases.includes(canvas.id);
    const button = chip(group.name, inside ? 'chip in' : 'chip', `${inside ? 'Take out of' : 'Put into'} ${group.name}`, async () => {
      const after = await groups.change({ do: inside ? 'remove' : 'add', group: group.id, canvas: canvas.id });
      if (after && home.on) regroup(after);
    });
    button.setAttribute('aria-pressed', String(inside));
    chips.append(button);
  }
  chips.append(chip('New group', 'chip new', '', () => {
    // The name is typed or said after these words, and the canvas goes into the group once it is there.
    if (fill('new canvas group')) [pending, named] = [canvas.id, undefined];
    else notice('Send or clear your words first, then choose “New group” again.', 7000);
  }));
  layer.append(chips);
}

/** Chooses the tile at a place of `walk`, by a click or an arrow. Only with canvas groups. */
function pick(place) {
  const row = walk[place];
  // Another tile was chosen, so the group that is being named is no longer for the one before.
  if (place !== at()) pending = named = undefined;
  picked = row && { id: row.id, section: row.key };
  mark();
  shown[place]?.button.scrollIntoView?.({ block: 'nearest' });
}

/**
 * The groups have changed: the same canvases under their groups as they are now. The numbers stay. The chosen tile
 * may stand under another group now, so it is kept where the person can see it, beside its chips.
 */
function regroup(next) {
  loads++;
  grouping = next;
  render();
  shown[at()]?.button.scrollIntoView?.({ block: 'nearest' });
}

function section(group) {
  const part = make('section', 'group');
  const heading = make('h3', '', group.name);
  heading.append(make('small', '', String(group.canvases.length)));
  part.append(heading);
  if (group.canvases.length) {
    const grid = make('div', 'tiles');
    grid.append(...group.canvases.map(canvas => tile(canvas, shown.length)));
    part.append(grid);
  } else part.append(make('p', 'none', 'Nothing here yet'));
  return part;
}

function render() {
  const joined = join(listed.canvases, grouping.groups);
  walk = rows(joined).map(row => ({ ...row, key: joined.sections[row.section]?.id }));
  shown = [];
  // One part for every group, above the canvases that are in none. Without groups there is nothing of this.
  extras.forEach(element => element.remove());
  extras = joined.sections.map(section);
  if (extras.length && joined.ungrouped.length) extras.push(make('h3', '', 'Ungrouped'));
  tiles.before(...extras);
  const all = joined.ungrouped.map(canvas => tile(canvas, shown.length));
  if (listed.create) {
    const fresh = make('button', 'tile new');
    fresh.type = 'button';
    const what = make('span', 'what');
    what.append(make('b', '', 'New canvas'), make('small', '', 'say “new canvas”'));
    const about = make('span', 'about');
    about.append(make('span', 'n'), what);
    fresh.append(make('span', 'picture', '+'), about);
    fresh.addEventListener('click', () => home.create());
    all.push(fresh);
  }
  tiles.replaceChildren(...all);
  said.textContent = hint(listed.canvases, listed.create);
  // They have their size only now that they are in the page.
  for (const { button, canvas } of shown) {
    const small = button.querySelector('canvas');
    if (small) preview(small, canvas.preview);
  }
  mark();
}

/** How many tiles stand beside each other, which is what up and down go by. */
const columns = () => (typeof getComputedStyle === 'undefined' ? 1 : getComputedStyle(tiles).gridTemplateColumns.split(' ').filter(Boolean).length || 1);

/** The words of a text as the server reads a sentence that acts at once: lower case, without marks and "please". */
const key = (text = '') => text.toLowerCase().split(/[^\p{L}\p{N}]+/u).filter(word => word && word !== 'please');

/** The name in the sentence that "New group" began, if the words still hold it: then that group is not made yet. */
function naming() {
  const [first, second, third, ...name] = key(document.getElementById('words')?.value);
  return first === 'new' && second === 'canvas' && third === 'group' ? name.join(' ') : undefined;
}

/**
 * The groups were changed, here or elsewhere. A group that was just made for a tile gets that tile's canvas. One that
 * is made while the sentence still stands in the words, or under another name, is somebody else's.
 */
async function changed(message) {
  const canvas = message.made && pending && naming() === undefined ? pending : undefined;
  if (!home.on) return;
  const mine = ++loads;
  const next = await groups.load();
  // Only the group with the name that was sent: a sentence that was refused made none, and the tile waits no less.
  const name = next.groups.find(group => group.id === message.made)?.name;
  if (canvas && canvas === pending && named && key(name).join(' ') === named) {
    pending = named = undefined;
    // This tells of another change, which comes by here again.
    groups.change({ do: 'add', group: message.made, canvas });
  }
  if (mine === loads && home.on) regroup(next);
}

/**
 * Whether a picture of the canvas says that Home has done its work. One of another canvas does: someone chose, here
 * or elsewhere. So does a change to the open one while Home is up unasked: the person went on with it, by speaking to
 * the assistant for example, and must see what happens to it.
 */
export const chosen = (message, { doc, rev, on, unasked }) =>
  doc !== undefined && (message.doc !== doc || (on && unasked && message.rev !== rev));

export const home = {
  on: false,
  /** The canvases that can be opened, each with its number, as the list stands here. The server hears of them. */
  get numbered() { return listed.canvases.filter(canvas => canvas.n && !canvas.problem).map(canvas => [canvas.n, canvas.id]); },

  /**
   * `notice(text, duration)` tells the person what went wrong, and `wait()` keeps dictated words from being sent by
   * themselves. Home shows by itself if there is a choice to make. `fill(text)` puts words into the empty composer for
   * the person to finish, and says whether it did.
   */
  start(given) {
    notice = given.notice;
    wait = given.wait || wait;
    fill = given.fill || fill;
    unheard();
    unheard = groups.listen(changed);
    // The name of a new group is known only while it stands in the words: once sent, they are empty.
    document.getElementById('words')?.addEventListener('input', () => { if (pending) named = naming() ?? named; });
    layer = make('div');
    layer.id = 'home';
    layer.setAttribute('aria-label', 'Canvases');
    const header = make('header');
    said = make('p');
    header.append(make('h2', '', 'Canvases'), said);
    tiles = make('div', 'tiles');
    layer.append(header, tiles);
    // A click here does not take the focus from the words, as on the canvas.
    layer.addEventListener('mousedown', event => event.preventDefault());
    document.getElementById('talk').before(layer);
    // Before anything else hears the key: Escape here must not stop the assistant as well.
    addEventListener('keydown', event => {
      const words = document.getElementById('words');
      const above = layers().some(element => Number(element.dataset.layer) > LAYER);
      const picking = home.on && grouping.on ? { rows: walk, at: at(), columns: columns() } : undefined;
      const meant = pressed(event, { on: home.on, typed: words.value, canvases: listed.canvases, focused: document.activeElement === words, above, picking });
      if (meant === undefined) return;
      event.preventDefault();
      event.stopImmediatePropagation();
      // The key was for Home, so words that were dictated before it are not sent behind its back.
      wait();
      if (meant === 'show') home.show();
      if (meant === 'hide') home.leave();
      if (meant.open) home.open(meant.open);
      if (meant.pick !== undefined) pick(meant.pick);
    }, { capture: true });
    // Another list of this kind takes the place of Home.
    if (typeof MutationObserver !== 'undefined') {
      // Only one that opens after Home: what was open when Home came makes way for it by itself.
      const other = () => { if (home.on && layers().some(element => Number(element.dataset.layer) === LAYER && !under.has(element))) home.hide(); };
      new MutationObserver(other).observe(document.body, { subtree: true, childList: true, attributes: true, attributeFilter: ['data-layer'] });
    }
    const first = asked;
    ask('/canvases').then(list => { if (list.home && first === asked) { unasked = true; home.show(list); } }).catch(() => {});
  },

  /** "open three" while Home shows: the third of the list as it stands there. Returns whether the words were that. */
  said(text) {
    const n = home.on ? spoken(text) : undefined;
    if (!n) return false;
    const meant = listed.canvases.find(canvas => canvas.n === n && !canvas.problem);
    if (meant) home.open(meant.id);
    else notice(`There is no canvas ${n}.`, 7000);
    return true;
  },

  /** Shows the canvases there are now, under their groups if there are any. */
  async show(list) {
    const mine = ++asked;
    const sorted = groups.load();
    try {
      list ||= await ask('/canvases');
    } catch (error) {
      return notice(error.message || 'The canvases could not be listed.', 7000);
    }
    const next = await sorted;
    // Closed, or another canvas opened, while the list was on its way: it is not wanted any more.
    if (mine !== asked) return;
    listed = list;
    grouping = next;
    loads++;
    picked = pending = named = undefined;
    home.on = true;
    // Groups that cannot be read are not shown, and the person must not take them for gone.
    if (next.problem) notice(next.problem, 7000);
    render();
    under = new WeakSet(layers().filter(element => Number(element.dataset.layer) === LAYER));
    layer.dataset.layer = LAYER;
    layer.classList.add('on');
    layer.scrollTop = 0;
  },

  hide() {
    asked++;
    home.on = false;
    picked = pending = named = undefined;
    if (layer) mark();
    layer?.classList.remove('on');
    layer?.removeAttribute('data-layer');
  },

  /** The person closes Home. If it came by itself, that is their choice of the canvas that is open. */
  leave() {
    home.hide();
    // This opens nothing: if another canvas was opened in the meantime, that one stays.
    if (unasked && doc) ask(`/canvases/${doc}/open`, 'POST', 'stay').catch(() => {});
    unasked = false;
  },

  async open(id) {
    try {
      await ask(`/canvases/${id}/open`, 'POST');
      unasked = false;
      home.hide();
    } catch (error) {
      notice(error.message, 7000);
    }
  },

  async create() {
    try {
      await ask('/canvases', 'POST');
      unasked = false;
      home.hide();
    } catch (error) {
      notice(error.message, 7000);
    }
  },

  /** Every picture of the canvas comes by here. */
  stage(message) {
    const other = doc !== undefined && message.doc !== doc;
    if (chosen(message, { doc, rev, on: home.on, unasked })) {
      // Going on with the open canvas is a choice of it, which the server hears, so that Home stays away.
      if (other) unasked = false;
      home.leave();
    }
    ({ doc, rev } = message);
  },
};
