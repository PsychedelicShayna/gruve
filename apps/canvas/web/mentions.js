// Finds what a sentence talks about among the things in view, so that each lights up at the moment it is mentioned.

const NUMBERS = 'zero one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty'.split(' ');
// Charts write days and months short, and voices say them long.
const DATES = 'monday tuesday wednesday thursday friday saturday sunday january february march april june july august september october november december'.split(' ');
/** Words that are in many names and say nothing about which one is meant. */
const COMMON = new Set(('about after again also around away back been before being both came come could does done down each even ever every first from gets give goes going have here into it just keep last less like long look made make many more most much need next only other over people same some still such take than that their them then there these they thing this those time together under until very want week well were what when where which while will with without work would year your').split(' '));

/** The words of a text in a comparable form, each with the place where it ends. */
function words(text) {
  return [...text.matchAll(/#?[\p{L}\p{N}]+(?:['’]\p{L}+)?/gu)].map(({ 0: word, index }) => ({ word: plain(word), end: index + word.length }));
}

function plain(word) {
  const bare = word.toLowerCase().normalize('NFD').replace(/\p{M}/gu, '').replace(/['’].*$/, '');
  if (DATES.includes(bare)) return bare.slice(0, 3);
  // Good enough to match "candle" with "candles".
  return bare.length > 3 ? bare.replace(/(?<!s)s$/, '') : bare;
}

/**
 * Where a text mentions one of the `things`, each `{ key, n, name, id }`. Gives `{ key, end }`, with the place where the
 * mention ends. A name counts in full, by a word that no other name has, or by the number on the thing.
 */
export function mentions(text, things) {
  const said = words(text), found = [];
  const add = (thing, end) => found.push({ key: thing.key, end });
  const names = things.map(({ name }) => words(name || '').map(w => w.word));
  const owners = new Map();
  const own = (word, i) => {
    if (word.length < 3 || COMMON.has(word) || /^\d+$/.test(word)) return;
    if (!owners.has(word)) owners.set(word, new Set());
    owners.get(word).add(i);
  };
  // Long texts are not names, and share words with everything.
  names.forEach((name, i) => name.length <= 7 && name.forEach(word => own(word, i)));
  // What a thing is called behind the scenes often describes it, but its visible name goes first.
  const named = new Set(names.flat());
  things.forEach(({ id }, i) => words(id || '').forEach(({ word }) => named.has(word) || own(word, i)));

  said.forEach(({ word, end }, at) => {
    const number = word.startsWith('#') ? Number(word.slice(1)) : said[at - 1]?.word === 'number' ? (/^\d+$/.test(word) ? Number(word) : NUMBERS.indexOf(word)) : -1;
    const whole = i => names[i].length > 0 && names[i].every((part, back) => said[at - names[i].length + 1 + back]?.word === part);
    things.forEach((thing, i) => {
      const only = owners.get(word)?.size === 1 && owners.get(word).has(i);
      if (thing.n === number || only || whole(i)) add(thing, end);
    });
  });
  return found;
}
