// Run with `bun test web`.
import { expect, test } from 'bun:test';
import { groups, join, rows, step, turn, within } from './groups.js';

const canvases = [{ id: 'a', n: 1 }, { id: 'b', n: 2 }, { id: 'c', n: 3 }, { id: 'd', n: 4 }];
const list = [
  { id: 'g-1', name: 'Budget', canvases: ['c', 'gone', 'a'] },
  { id: 'g-2', name: 'Travel', canvases: [] },
  { id: 'g-3', name: 'Plans', canvases: ['a'] },
];

test('canvases stand under their groups with the numbers the library gave them', () => {
  const joined = join(canvases, list);
  expect(joined.sections.map(section => [section.name, section.canvases.map(canvas => canvas.n)])).toEqual([['Budget', [3, 1]], ['Travel', []], ['Plans', [1]]]);
  expect(joined.ungrouped.map(canvas => canvas.id)).toEqual(['b', 'd']);
  expect(join(canvases, [])).toEqual({ sections: [], ungrouped: canvases });
});

test('the arrows walk over the tiles as they are shown', () => {
  const all = rows(join(canvases, list));
  expect(all.map(row => [row.id, row.section])).toEqual([['c', 0], ['a', 0], ['a', 2], ['b', 3], ['d', 3]]);
  const state = at => ({ rows: all, at, columns: 2 });
  expect(step(state(-1), 'ArrowRight')).toBe(0);
  expect([step(state(0), 'ArrowRight'), step(state(0), 'ArrowLeft'), step(state(4), 'ArrowRight')]).toEqual([1, 0, 4]);
  // Down from the second tile of a line goes to the last of a shorter one, and up from the first line stays.
  expect([step(state(1), 'ArrowDown'), step(state(2), 'ArrowDown'), step(state(4), 'ArrowUp'), step(state(0), 'ArrowUp')]).toEqual([2, 3, 2, 0]);
  expect(step(state(0), 'Enter')).toBeUndefined();
  expect(step({ rows: [], at: -1, columns: 2 }, 'ArrowDown')).toBe(-1);
});

test('the filter of the switcher steps through All and the groups, and stops at the ends', () => {
  expect([turn(list, null, 1), turn(list, 'g-1', 1), turn(list, 'g-3', 1), turn(list, 'g-1', -1), turn(list, null, -1)]).toEqual(['g-1', 'g-2', 'g-3', null, null]);
  expect(within(canvases, list, 'g-1').map(canvas => canvas.id)).toEqual(['a', 'c']);
  expect(within(canvases, list, null)).toBe(canvases);
  expect(within(canvases, list, 'g-9')).toBe(canvases);
});

test('a page hears of a change and shows a note, and a canvas without the experiment has no groups', async () => {
  const said = [], seen = [];
  groups.start({ notice: (text, duration) => said.push([text, duration]) });
  const stop = groups.listen(message => seen.push(message.made));
  groups.hear({ type: 'groups', changed: true, made: 'g-4' });
  groups.hear({ type: 'groups', note: 'Sign-up is in Budget now' });
  stop();
  groups.hear({ type: 'groups', changed: true });
  expect([seen, said]).toEqual([['g-4'], [['Sign-up is in Budget now', 2500]]]);
  let asked = 0;
  globalThis.fetch = async () => { asked++; return { ok: false, status: 404 }; };
  expect(await groups.load()).toEqual({ on: false, save: false, problem: null, groups: [] });
  expect((await groups.load()).on).toBe(false);
  expect(asked).toBe(1);
  groups.forget();
  await groups.load();
  expect(asked).toBe(2);
  groups.forget();
});

test('a change is sent as it is and gives the groups after it, and a refusal is told in the words of the server', async () => {
  const said = [], sent = [];
  groups.start({ notice: (text, duration) => said.push([text, duration]) });
  const after = { save: true, problem: null, groups: [{ id: 'g-1', name: 'Budget', canvases: ['main'] }] };
  globalThis.fetch = async (path, given) => { sent.push([path, given.method, given.headers['content-type'], given.body]); return { ok: true, status: 200, json: async () => after }; };
  expect(await groups.change({ do: 'add', group: 'g-1', canvas: 'main' })).toEqual({ ...after, on: true });
  expect(sent).toEqual([['/groups', 'POST', 'application/json', '{"do":"add","group":"g-1","canvas":"main"}']]);
  globalThis.fetch = async () => ({ ok: false, status: 409, text: async () => 'There is a group “Budget” already.' });
  expect(await groups.change({ do: 'create', name: 'budget' })).toBeUndefined();
  // A server that cannot be reached is told too.
  globalThis.fetch = async () => { throw new Error('gone'); };
  expect(await groups.change({ do: 'delete', group: 'g-1' })).toBeUndefined();
  expect(said).toEqual([['There is a group “Budget” already.', 7000], ['The groups could not be changed.', 7000]]);
});
