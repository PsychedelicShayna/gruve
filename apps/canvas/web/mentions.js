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

/** One number or word. A comma between digits is part of a number only if thousands follow it: "1,200", but "1,2 and 3". */
const WORD = /#?(?:\d{1,3}(?:,\d{3})+(?!,?\d)(?:\.\d+)?|\d+(?:\.\d+)*|[\p{L}\p{N}]+(?:['’]\p{L}+)?)/gu;
/** The end of a text that can be the beginning of such a number. */
const LARGE_PART = /(?<![\p{L}\p{N}]|\d\.)\d{1,3}(?:,\d{3})*,\d{1,2}$/u;
/** Between two words, this begins something new. */
const STOP = /[.!?…:;\n]/;

/**
 * Where a link leads, which the voice leaves out, also while it is still being written. Of a bare address it says the place.
 * Both can have brackets themselves. With one that is never closed, the first one that closes ends a link.
 */
const TARGET = new RegExp([
  /(?<=(?<![\p{L}\p{N}_)\]])\[[^\]\n]*\]\()(?:(?:[^()\n]|\((?:[^()\n]|\([^()\n]*\))*\))+(?=\))|[^\n]+$|[^)\n]+)/,
  /(?<=:\/\/[^\s/?#)>"]*)[/?#](?:[^\s()>"]|\((?:[^\s()>"]|\([^\s()>"]*\)?)*\)?)*/,
].map(({ source }) => source).join('|'), 'gu');
/** A text without what nobody says, and with everything else where it was. */
const said = text => text.replace(TARGET, all => ' '.repeat(all.length));

/** The words of a text in a comparable form, each with where it is, how it is written, and what is between it and the last. */
function words(text) {
  let end = 0;
  return [...text.matchAll(WORD)].map(({ 0: whole, index }) => {
    const gap = text.slice(end, index);
    end = index + whole.length;
    // "Tom's" is Tom, but "we've" is not "we".
    const [, bare, tail] = whole.match(/^(.*?)(?:['’](\p{L}+))?$/u);
    const owns = tail?.toLowerCase() === 's' && !COMMON.has(plain(bare));
    const word = owns || !tail ? bare : whole;
    return { word: plain(word), as: word, short: Boolean(tail) && !owns, gap, from: index, to: end };
  });
}

function bared(word) {
  return word.toLowerCase().normalize('NFD').replace(/\p{M}/gu, '').replace(/['’]/g, '');
}

function plain(word) {
  const bare = bared(word);
  if (DATES.includes(bare)) return bare.slice(0, 3);
  // Good enough to match "candle" with "candles".
  return bare.length > 3 ? bare.replace(/(?<!s)s$/, '') : bare;
}

const DAYS = new Set(DATES.map(plain));
const capital = word => /^\p{Lu}/u.test(word);
/** Whether a word that is still being written can become this one of a name. */
const becomes = (part, { word, as }) => bared(as).startsWith(bared(part)) || (DAYS.has(word) && DATES.some(day => plain(day) === word && day.startsWith(bared(part))));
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

  return text => find(said(text), things, whole, owners);
}

function find(text, things, whole, owners) {
  const said = words(text), found = [];
  // Without anything after it, the last word may not be whole yet.
  const partial = said.length > 0 && said.at(-1).to === text.length ? said.length - 1 : -1;
  // A large number that is only half there, such as "1,2" of "1,200", looks like two, but can still become one word.
  const half = text.match(LARGE_PART), first = half ? said.findIndex(({ from }) => from === half.index) : -1;
  const ahead = first < 0 ? said : [...said.slice(0, first), { ...said[first], word: half[0], as: half[0], to: text.length }];
  const starts = at => at === 0 || /[.!?…:\n]/.test(text.slice(said[at - 1].to, said[at].from));
  const quoted = (at, end) => /["'“„‘«*`]$/.test(text.slice(0, said[at].from)) && /^["'”“’»*`]/.test(text.slice(said[end - 1].to));
  const add = (all, at, end, open = false) => all.forEach(i => {
    const { surface, key } = things[i], last = found.findLast(m => m.i === i);
    // "The green candles" is one mention of the thing, not two, unless something else was said in between.
    const same = last && at - last.end <= 1 && found.at(-1).end <= last.end && !said.slice(last.end, at + 1).some(({ gap }) => STOP.test(gap));
    if (same) Object.assign(last, { to: said[end - 1].to, end, open });
    else found.push({ i, surface, key, from: said[at].from, to: said[end - 1].to, end, open });
  });

  /** Whether words that could mean anything are used as this name. */
  const meant = (name, at) => {
    const end = at + name.length, said_ = said.slice(at, end), next = said[end]?.word;
    if (name.length === 1 && DAYS.has(name[0].word)) {
      return capital(said_[0].as) && !(['may', 'mar'].includes(name[0].word) && starts(at) && PEOPLE.has(next) && close(said[end].gap));
    }
    if (!name.every(vague)) return true;
    if (quoted(at, end)) return true;
    if (said[at - 1]?.word === 'the' && PLACES.has(next)) return true;
    return !starts(at) && !name.every(({ word }) => word === 'i' || amount(word)) && name.some(({ as }) => capital(as)) && name.every(({ as }, k) => as === said_[k].as);
  };

  /** A name began that the text can still complete. Until that is clear, a shorter one inside it means nothing. */
  let coming = false;
  /** "May" at the start is a month only if nobody asks for something with it. */
  const asks = (name, at) => name.length === 1 && ['may', 'mar'].includes(name[0].word) && starts(at) && (at + 1 === partial || (at + 1 === said.length && close(text.slice(said[at].to))));

  for (let at = 0; at < said.length;) {
    const number = numbered(said, at, text, partial);
    if (number) {
      // Every surface counts for itself. If several have this number, it is the one that was talked about, or the first.
      const all = things.flatMap((thing, i) => (thing.n === number.n ? [i] : []));
      const surfaces = [...new Set(all.map(i => things[i].surface))], latest = found.at(-1)?.surface;
      const surface = surfaces.includes(latest) ? latest : surfaces[0];
      add(all.filter(i => things[i].surface === surface), at, number.end, number.open || coming);
      at = number.end;
      continue;
    }
    const names = whole.get(said[at].word) || [];
    // A new sentence is no part of a name, unless the name has such a mark itself, like "Dr. Moon".
    const joined = (name, k) => k === 0 || !STOP.test(said[at + k].gap) || STOP.test(name[k].gap);
    const fits = names.find(({ name }) => name.every(({ word }, k) => said[at + k]?.word === word && joined(name, k)) && meant(name, at));
    // A longer name may be on its way, also in the middle of a word.
    const after = text.slice(said.at(-1).to);
    const longer = names.some(({ name }) => {
      const rest = ahead.slice(at), last = rest.length - 1, next = name[last + 1];
      if (last < 0 || last >= name.length) return false;
      // "Release 1." can become "Release 1.5", and "St." can become "St. Louis", but "Tea." is no "Tea Time".
      const grows = after === '' ? rest[last].word === name[last].word || becomes(rest[last].as, name[last]) : bared(name[last].as).startsWith(bared(rest[last].as + after));
      const goes = next && rest[last].word === name[last].word && (!STOP.test(after) || STOP.test(next.gap));
      return (grows || goes) && rest.every(({ word }, k) => (word === name[k].word || (k === last && grows)) && joined(name, k));
    });
    coming ||= longer;
    if (fits) {
      const end = at + fits.name.length, last = said[end - 1];
      // "Budget 1" can become "Budget 1,200", which is something else.
      const counts = /\d$/.test(last.word) && GOES_ON.test(text.slice(last.to));
      add(fits.things, at, end, coming || counts || asks(fits.name, at));
      at = end;
      continue;
    }
    const only = owners.get(said[at].word);
    if (only?.size === 1 && !said[at].short) add([...only], at, at + 1, coming);
    at++;
  }
  return found.map(({ surface, key, from, to, open }) => ({ surface, key, from, to, open }));
}

const LARGE = ['hundred', 'thousand', 'million'];
/** Between the words of one number, and between a number and what makes it a larger one, there is only this. */
const CLOSE = /^(?:[^\S\n]|[\u2010-\u2013-])*$/;
/** The same, although some of it may be emphasized. */
const close = gap => CLOSE.test(gap.replace(/[*_]/g, ''));
/** At the end of a text, digits can follow this: "1.5", "1,200", "1,200,000". */
const GOES_ON = /^(?:\.|(?:,\d{3})*,\d{0,2})?$/;

/**
 * The number of a thing, if one is said here: "#3", "number 3", "number twenty-one", or one more after "numbers 3 and".
 * It is `open` while what comes next could still make it another one.
 */
function numbered(said, at, text, partial) {
  const { word } = said[at];
  if (/^#\d+$/.test(word)) return { n: Number(word.slice(1)), end: at + 1, open: GOES_ON.test(text.slice(said[at].to)) };
  const stops = i => /[.!?…\n]/.test(said[i].gap);
  if (at === 0 || stops(at)) return null;
  let before = at - 1;
  // Back over the list to the word that says what it is a list of.
  while (before > 0 && !stops(before) && (said[before].word === 'and' || said[before].word === 'or' || value(said, before))) before--;
  const list = /^numbers$/i.test(said[before].as);
  if (!list && said[at - 1].word !== 'number') return null;
  const found = value(said, at);
  if (!found) return null;
  const next = said[found.end], after = text.slice(said[found.end - 1].to);
  // "Number one hundred" is not number one, and neither is "number 1.5".
  if ((next && CLOSE.test(next.gap) && LARGE.includes(next.word)) || (list ? /^\.\d/ : /^[-.,]\d/).test(after)) return null;
  const more = found.tens ? [...NUMBERS.slice(1, 10), ...LARGE] : LARGE;
  const grows = next && found.end === partial && CLOSE.test(next.gap) && more.some(name => name.startsWith(bared(next.as)));
  return { ...found, open: Boolean(grows) || (!next && CLOSE.test(after)) || GOES_ON.test(after) };
}

function value(said, at) {
  const { word } = said[at];
  if (/^\d+$/.test(word)) return { n: Number(word), end: at + 1 };
  // "Sixes" is plain "sixe", so nothing but the numbers themselves is in these lists.
  if (NUMBERS.includes(word)) return { n: NUMBERS.indexOf(word), end: at + 1 };
  if (!TENS.includes(word)) return null;
  const next = said[at + 1], ones = next && CLOSE.test(next.gap) ? NUMBERS.indexOf(next.word) : -1, joined = ones > 0 && ones < 10;
  return { n: (TENS.indexOf(word) + 2) * 10 + (joined ? ones : 0), tens: !joined, end: at + (joined ? 2 : 1) };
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
