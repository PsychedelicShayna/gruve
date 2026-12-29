// Groups of canvases: a name for some of them, so that Home shows them together and the switcher can show one group
// at a time. An experiment: while the canvas runs without `--groups`, `/groups` answers 404, `groups.load()` says
// `on: false`, and Home and the switcher are what they are without this file.
//
// Nothing here draws. The helpers are pure, and `groups` talks to the server. Home (home.js) and the switcher
// (navigation.js) show what they give.

/**
 * The canvases of the library's list under their groups. `canvases` are the entries of `GET /canvases`, each with the
 * number it is opened by, and `list` the groups of `GET /groups`. Gives `{ sections, ungrouped }`: one section
 * `{ id, name, canvases }` for every group in its stored order, each with the entries of its canvases in the order
 * they were added, and then the entries that are in no group, in the library's order. An id the library does not list
 * is left out, a group with nothing in it stays, and a canvas in two groups is in both sections. No entry is changed:
 * a number means the same canvas everywhere. Without groups, `ungrouped` is all of `canvases`.
 */
export function join(canvases = [], list = []) {
  const known = new Map(canvases.map(canvas => [canvas.id, canvas]));
  const sections = list.map(group => ({ id: group.id, name: group.name, canvases: group.canvases.map(id => known.get(id)).filter(Boolean) }));
  const grouped = new Set(sections.flatMap(section => section.canvases.map(canvas => canvas.id)));
  return { sections, ungrouped: canvases.filter(canvas => !grouped.has(canvas.id)) };
}

/**
 * The tiles of Home in the order they are shown, for the keys that walk over them: `{ id, n, section, problem }` for
 * every entry of every section and then for the ungrouped ones. `section` counts the sections from 0, and the
 * ungrouped ones are the last. A canvas in two groups is two rows.
 */
export function rows(joined) {
  const parts = [...joined.sections.map(section => section.canvases), joined.ungrouped];
  return parts.flatMap((part, section) => part.map(({ id, n, problem }) => ({ id, n, section, problem })));
}

/**
 * Where an arrow key leads in Home. `state` is `{ rows, at, columns }`: the rows of `rows()`, the place of the chosen
 * one (-1 for none), and how many tiles stand beside each other. Gives the place to choose, the same one if there is
 * nowhere to go, or undefined for a key that is no arrow. Left and right walk through everything in order. Up and
 * down keep the column, within a section and from one section to the next that has tiles.
 */
export function step({ rows: list = [], at = -1, columns = 1 }, key) {
  if (!['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown'].includes(key)) return undefined;
  if (!list.length) return -1;
  if (at < 0 || at >= list.length) return 0;
  if (key === 'ArrowLeft') return Math.max(at - 1, 0);
  if (key === 'ArrowRight') return Math.min(at + 1, list.length - 1);
  // Every section begins a line of its own.
  const lines = [];
  list.forEach((row, i) => {
    const last = lines.at(-1);
    if (last && list[last[0]].section === row.section && last.length < Math.max(columns, 1)) last.push(i);
    else lines.push([i]);
  });
  const line = lines.findIndex(places => places.includes(at));
  const next = lines[line + (key === 'ArrowDown' ? 1 : -1)];
  return next ? next[Math.min(lines[line].indexOf(at), next.length - 1)] : at;
}

/**
 * The canvases the switcher shows under a filter: all of them for `null`, and for the id of a group those that are in
 * it, in the library's order, which is the one used last first. A filter that names no group is no filter.
 */
export function within(canvases = [], list = [], filter = null) {
  const group = list.find(group => group.id === filter);
  return group ? canvases.filter(canvas => group.canvases.includes(canvas.id)) : canvases;
}

/**
 * The filter beside this one in the switcher's line, which reads All and then every group: `way` is 1 for right and
 * -1 for left. It stops at both ends. Gives the id of a group, or `null` for All.
 */
export function turn(list = [], filter = null, way = 1) {
  const names = [null, ...list.map(group => group.id)];
  const at = Math.max(names.indexOf(filter), 0);
  return names[Math.min(Math.max(at + way, 0), names.length - 1)];
}

const OFF = { on: false, save: false, problem: null, groups: [] };
let notice = () => {}, off = false;
const heard = new Set();

export const groups = {
  /** `notice(text, duration)` tells the person something in a line. */
  start(given) {
    notice = given.notice || notice;
  },

  /**
   * The groups as they are now: `{ on, save, problem, groups }`. `on` is false while the experiment is off, which is
   * asked once for every page, and `groups` is empty then. It never fails: what cannot be fetched is no groups.
   */
  async load() {
    if (off) return OFF;
    const reply = await fetch('/groups').catch(() => undefined);
    if (reply?.status === 404) off = true;
    if (!reply?.ok) return OFF;
    return { ...OFF, ...await reply.json(), on: true };
  },

  /** Asks again whether the experiment is on, for a page that finds its canvas started anew. */
  forget() {
    off = false;
  },

  /**
   * Makes one change, such as `{ do: 'add', group, canvas }`, and gives the groups as they are after it. A change that
   * is refused is told to the person and gives undefined.
   */
  async change(change) {
    const reply = await fetch('/groups', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(change) }).catch(() => undefined);
    if (reply?.ok) return { ...OFF, ...await reply.json(), on: true };
    const words = reply ? await reply.text().catch(() => '') : '';
    notice(words || 'The groups could not be changed.', 7000);
    return undefined;
  },

  /** `listen(message => …)` is called when the groups have changed, here or in another window. Returns how to stop. */
  listen(listener) {
    heard.add(listener);
    return () => heard.delete(listener);
  },

  /**
   * Every `{ type: 'groups' }` message comes by here: `changed` (with `made`, the id of a group that was just
   * created) goes to whoever listens, and a `note` is shown for a moment.
   */
  hear(message) {
    if (message.note) notice(message.note, 2500);
    if (message.changed) heard.forEach(listener => listener(message));
  },
};
