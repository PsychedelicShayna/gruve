// Finds what a sentence talks about among the things in view, so that each lights up at the moment it is mentioned. When
// in doubt nothing lights up: a light on the wrong thing misleads, a missing one is hardly noticed.

const NUMBERS = 'zero one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen'.split(' ');
const TENS = 'twenty thirty forty fifty sixty seventy eighty ninety'.split(' ');
// Charts write days and months short, and voices say them long.
const DATES = 'monday tuesday wednesday thursday friday saturday sunday january february march april may june july august september october november december'.split(' ');
/** Words that are in many names and say nothing about which one is meant. */
const COMMON = new Set((
  'a about after again all also am an and any are around as at away back be been before being big both but by came can come could day did do does done down each even ever every few first for from get gets give go goes going good got had has have he her here him his how i if in into is it its just keep last least less let like long look made make many may me more most much my need new next no not now of off old on one only or other our out over own people put same say see she should so some still such take than that the their them then there these they thing this those three time to together too two under until up us use very want was way we week well were what when where which while who why will with without work would year yes yet you your').split(' ').map(plain));
/** What is between "the" and one of these is a name, however ordinary its words are. */
const PLACES = new Set('column list card task board chart bar slice line group box note lane label'.split(' '));
/** After "May", these say that it is no month. */
const PEOPLE = new Set('i we you he she it they this that the a'.split(' '));

/** The words of a text in a comparable form, each with where it is and how it is written. */
function words(text) {
  return [...text.matchAll(/#?(?:\d+(?:[.,]\d+)*|[\p{L}\p{N}]+(?:['’]\p{L}+)?)/gu)].map(({ 0: whole, index }) => {
    // "Tom's" is Tom, but "we've" is not "we".
    const [, bare, tail] = whole.match(/^(.*?)(?:['’](\p{L}+))?$/u);
    const owns = tail?.toLowerCase() === 's' && !COMMON.has(plain(bare));
    const word = owns || !tail ? bare : whole;
    return { word: plain(word), as: word, short: Boolean(tail) && !owns, from: index, to: index + whole.length };
  });
}

function plain(word) {
  const bare = word.toLowerCase().normalize('NFD').replace(/\p{M}/gu, '').replace(/['’]/g, '');
  if (DATES.includes(bare)) return bare.slice(0, 3);
  // Good enough to match "candle" with "candles".
  return bare.length > 3 ? bare.replace(/(?<!s)s$/, '') : bare;
}

const DAYS = new Set(DATES.map(plain));
const capital = word => /^\p{Lu}/u.test(word);
/** Years are names. Smaller numbers are mostly just numbers. */
const amount = word => /^\d/.test(word) && !/^\d{4}$/.test(word);
const vague = ({ word, short }) => short || COMMON.has(word) || amount(word) || word.length < 2;

/**
 * Learns what can be talked about, as `{ surface, key, n, name, id }`, and gives a function that finds it in a text: a
 * list of `{ surface, key, from, to }` in the order of the text, with `open` if the text could still go on to mean
 * something else. A thing is meant by its whole name, by a word that nothing else in view has, or by its number.
 */
export function known(things) {
  const names = things.map(({ name }) => words(name || ''));
  /** The whole names by their first word, the longest first. */
  const whole = new Map();
  names.forEach((name, i) => {
    if (!name.length) return;
    const alike = whole.get(name[0].word) || [];
    const same = alike.find(other => other.name.length === name.length && other.name.every((w, k) => w.word === name[k].word));
    if (same) same.things.push(i); else alike.push({ name, things: [i] });
    whole.set(name[0].word, alike.sort((a, b) => b.name.length - a.name.length));
  });
  const owners = new Map();
  const own = (word, i) => {
    if (vague(word) || word.word.length < 3 || /^\d/.test(word.word) || DAYS.has(word.word)) return;
    owners.set(word.word, (owners.get(word.word) || new Set()).add(i));
  };
  // Long texts are not names, and share words with everything.
  names.forEach((name, i) => name.length <= 7 && name.forEach(word => own(word, i)));
  // What a thing is called behind the scenes often describes it, but the visible names go first.
  const visible = new Set(names.flat().map(({ word }) => word));
  things.forEach(({ id }, i) => words(id || '').forEach(word => visible.has(word.word) || own(word, i)));

  return text => find(text, things, whole, owners);
}

function find(text, things, whole, owners) {
  const said = words(text), found = [];
  const starts = at => at === 0 || /[.!?…:\n]/.test(text.slice(said[at - 1].to, said[at].from));
  const quoted = (at, end) => /["'“„‘«*`]$/.test(text.slice(0, said[at].from)) && /^["'”“’»*`]/.test(text.slice(said[end - 1].to));
  const add = (all, at, end, open = false) => all.forEach(i => {
    const { surface, key } = things[i], last = found.findLast(m => m.i === i);
    // "The green candles" is one mention of the thing, not two.
    if (last && at - last.end <= 1) Object.assign(last, { to: said[end - 1].to, end, open });
    else found.push({ i, surface, key, from: said[at].from, to: said[end - 1].to, end, open });
  });

  /** Whether words that could mean anything are used as this name. */
  const meant = (name, at) => {
    const end = at + name.length, said_ = said.slice(at, end), next = said[end]?.word;
    if (name.length === 1 && DAYS.has(name[0].word)) {
      return capital(said_[0].as) && !(['may', 'mar'].includes(name[0].word) && starts(at) && PEOPLE.has(next));
    }
    if (!name.every(vague)) return true;
    if (quoted(at, end)) return true;
    if (said[at - 1]?.word === 'the' && PLACES.has(next)) return true;
    return !starts(at) && !name.every(({ word }) => word === 'i' || amount(word)) && name.some(({ as }) => capital(as)) && name.every(({ as }, k) => as === said_[k].as);
  };

  for (let at = 0; at < said.length;) {
    const number = numbered(said, at, text);
    if (number) {
      // Every surface counts for itself. If several have this number, it is the one that was talked about, or the first.
      const all = things.flatMap((thing, i) => (thing.n === number.n ? [i] : []));
      const surfaces = [...new Set(all.map(i => things[i].surface))], latest = found.at(-1)?.surface;
      const surface = surfaces.includes(latest) ? latest : surfaces[0];
      add(all.filter(i => things[i].surface === surface), at, number.end, number.open && number.end === said.length);
      at = number.end;
      continue;
    }
    const names = whole.get(said[at].word) || [];
    const fits = names.find(({ name }) => name.every(({ word }, k) => said[at + k]?.word === word) && meant(name, at));
    // A longer name may be on its way.
    const longer = names.some(({ name }) => at + name.length > said.length && said.slice(at).every(({ word }, k) => word === name[k].word));
    if (fits) {
      add(fits.things, at, at + fits.name.length, longer);
      at += fits.name.length;
      continue;
    }
    const only = owners.get(said[at].word);
    if (only?.size === 1 && !said[at].short) add([...only], at, at + 1, longer);
    at++;
  }
  return found.map(({ surface, key, from, to, open }) => ({ surface, key, from, to, open }));
}

/** The number of a thing, if one is said here: "#3", "number 3", "number twenty-one", or one more after "numbers 3 and". */
function numbered(said, at, text) {
  const { word } = said[at];
  if (/^#\d+$/.test(word)) return { n: Number(word.slice(1)), end: at + 1 };
  let before = at - 1;
  // Back over the list to the word that says what it is a list of.
  while (before > 0 && (said[before].word === 'and' || said[before].word === 'or' || value(said, before))) before--;
  const list = said[before] && /^numbers$/i.test(said[before].as);
  if (!list && said[at - 1]?.word !== 'number') return null;
  const found = value(said, at);
  // "Number one hundred" is not number one.
  if (!found || /^(hundred|thousand|million)$/.test(said[found.end]?.word) || /^-?\d/.test(text.slice(said[found.end - 1].to))) return null;
  return found;
}

function value(said, at) {
  const { word } = said[at];
  if (/^\d+$/.test(word)) return { n: Number(word), end: at + 1 };
  // "Sixes" is plain "sixe", so nothing but the numbers themselves is in these lists.
  if (NUMBERS.includes(word)) return { n: NUMBERS.indexOf(word), end: at + 1 };
  if (!TENS.includes(word)) return null;
  const ones = NUMBERS.indexOf(said[at + 1]?.word), joined = ones > 0 && ones < 10;
  return { n: (TENS.indexOf(word) + 2) * 10 + (joined ? ones : 0), open: !joined, end: at + (joined ? 2 : 1) };
}

/** Follows texts while they are said and calls `light(mention)` once for every mention, when its last word begins. */
export class Listener {
  constructor(light) {
    this.light = light;
    this.things = [];
    this.find = null;
    this.line = null;
    this.past = 0;
    this.seen = '';
  }

  /** What is in view now. */
  among(things) {
    [this.things, this.find] = [things, null];
    this.seen = '';
  }

  /** `to` is how much of the text has been said, and `done` whether nothing will be added to it. */
  hear({ line, text, to, done }) {
    const now = `${line} ${to} ${done} ${text.length}`;
    if (this.seen === now) return;
    this.seen = now;
    if (this.line !== line) [this.line, this.past] = [line, 0];
    this.find ??= known(this.things);
    const { past } = this;
    for (const mention of this.find(text)) {
      if (mention.from < past) continue;
      // The last word may still grow, and a name may still go on.
      const waits = !done && (mention.to === text.length || mention.open);
      if (mention.to > to || waits) break;
      this.light(mention);
      this.past = Math.max(this.past, mention.to);
    }
  }
}
