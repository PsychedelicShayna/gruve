// Run with `bun test web`.
import { expect, test } from 'bun:test';
import { known, Listener } from './mentions.js';

/** Things on one surface, named by letters in their order. */
const named = (...names) => names.map((name, i) => ({ surface: 's', key: String.fromCharCode(97 + i), n: 100 + i, name }));
const keys = (text, things) => known(things)(text).map(m => m.key).join('');

const plan = [
  { surface: 's', key: 'a', n: 1, name: 'Order the candles', id: 'candles' },
  { surface: 's', key: 'b', n: 2, name: 'Order the cake', id: 'cake' },
  { surface: 's', key: 'c', n: 3, name: 'Fri', id: 'x1' },
  { surface: 's', key: 'd', n: 4, name: '', id: 'rain-barrel' },
  { surface: 's', key: 'e', n: 14, name: 'To do', id: 'todo' },
  { surface: 's', key: 'f', n: 21, name: 'Lights', id: 'lights' },
];

test('a thing is known by its name, a word only it has, or its number', () => {
  expect(keys('Tom brings the candle.', plan)).toBe('a');
  expect(keys('We still have to order things.', plan)).toBe('');
  expect(keys('Number two and #14, but not 3.', plan)).toBe('be');
  expect(keys('Move it to the to do column.', plan)).toBe('e');
});

test('spoken and written forms match', () => {
  expect(keys('Friday was long.', plan)).toBe('c');
  expect(keys("The barrel's full.", plan)).toBe('d');
});

test('a mention ends where its last word does, and is one however many words it has', () => {
  expect(known(plan)('Then the cake!')).toEqual([{ surface: 's', key: 'b', from: 9, to: 13, open: false }]);
  expect(keys('The big red candles.', named('red candles for the big table'))).toBe('a');
});

test('words that are in several names, or in long texts, mean nothing', () => {
  expect(keys('Tea on a holiday, black tea.', named('Green tea', 'Black tea', 'It rained on every single day of our holiday in Greece'))).toBe('b');
});

test('the longest name that fits is meant', () => {
  const things = named('Tea', 'Green tea', 'York', 'New York', 'To do', 'To do later');
  expect(keys('Green tea is out.', things)).toBe('b');
  expect(keys('Tea is out.', things)).toBe('a');
  expect(keys('From York to New York.', things)).toBe('cd');
  expect(keys('It is in the to do later column, not in "To do".', things)).toBe('fe');
});

test('ordinary words are no names, unless they are clearly used as one', () => {
  const things = named('The', 'It', 'We', 'May', 'Will', 'To do', 'Sat');
  for (const text of ["The end. It works. We've done it.", 'May I? Will it?', 'You may, and it will.', 'There is much to do.', 'The cat sat there.', "It's fine, isn't it?"]) {
    expect([text, keys(text, things)]).toEqual([text, '']);
  }
  expect(keys('In May we ask Will.', things)).toBe('de');
  expect(keys('May was good, and Saturday too.', things)).toBe('dg');
  expect(keys('The film "It" and the it card.', things)).toBe('bb');
});

test('numbers are read as people say them', () => {
  const things = [1, 2, 3, 20, 21, 100].map(n => ({ surface: 's', key: `${n} `, n, name: '' }));
  const said = text => keys(text, things).trim();
  expect(said('Number twenty-one.')).toBe('21');
  expect(said('Number twenty.')).toBe('20');
  expect(said('Number 1.5 and number one hundred.')).toBe('');
  expect(said('Numbers 1, 2 and 3 are done.')).toBe('1 2 3');
  expect(said('Two of them, and 3 more.')).toBe('');
  // Amounts on an axis are not talked about just because the same amount is.
  expect(keys('There are 5 in 2024.', named('5', '1.5', '2024'))).toBe('c');
});

test('numbers end where a list or a sentence does', () => {
  const things = [1, 2, 3, 20, 21].map(n => ({ surface: 's', key: `${n} `, n, name: '' }));
  for (const [text, right] of [
    ['Numbers twenty, one and two.', '20 1 2'], ['Number twenty. One is enough.', '20'], ['Numbers one, two. Three more remain.', '1 2'],
    ['Numbers 1,2 and 3.', '1 2 3'], ['Numbers 1, 2, 3', '1 2 3'], ['Number 1,5 of it.', ''], ['Number 1,200.', ''], ['Numbers 20-21.', '20 21'],
    ['What number? Three.', ''], ['Number twenty one.', '21'], ['Number two thousand.', ''], ['Number two. Thousands came.', '2'],
  ]) expect([text, keys(text, things).trim()]).toEqual([text, right]);
});

test('names do not go on from one sentence into the next', () => {
  expect(keys('We see the garden. Plan it.', named('Garden plan', 'Plan', 'Garden'))).toBe('cb');
  expect(known(named('Green tea', 'Black tea'))('It is green. Tea is hot.')).toEqual([{ surface: 's', key: 'a', from: 6, to: 11, open: false }]);
  expect(keys('Ask Dr. Moon.', named('Dr. Moon', 'Moon'))).toBe('a');
});

test('another mention in between makes it two', () => {
  const things = [{ surface: 's', key: 'p', n: 1, name: 'Plan' }, { surface: 's', key: 's', n: 2, name: 'Sun' }, { surface: 't', key: 'g', n: 1, name: 'Garden' }, { surface: 't', key: 'm', n: 2, name: 'Moon' }];
  expect(keys('Garden. Plan. Garden. Number two.', things)).toBe('gpgm');
  expect(keys('Garden, garden.', things)).toBe('g');
});

test('while a name or a number is still being written, nothing shorter lights up', () => {
  const lit = [], listener = new Listener(({ key }) => lit.push(key));
  const numbers = [1, 20, 21].map(n => ({ surface: 's', key: `${n} `, n, name: '' }));
  listener.among([...named('Green', 'Green tea', 'Fri', 'Tea Fri'), ...numbers]);
  let line = 0;
  /** What is lit after each letter, up to the end. */
  const write = text => {
    line++;
    for (let i = 1; i <= text.length; i++) listener.hear({ line, text: text.slice(0, i), to: i, done: i === text.length });
    return lit.splice(0).join('').trim();
  };
  expect(write('Green tea.')).toBe('b');
  expect(write('Green tents.')).toBe('a');
  expect(write('Green')).toBe('a');
  expect(write('My tea Friday is hot.')).toBe('d');
  expect(write('Number twenty-one.')).toBe('21');
  expect(write('Number twenty-owls.')).toBe('20');
  expect(write('Number one hundred.')).toBe('');
  expect(write('Number one has it.')).toBe('1');
  // Once a sentence is over, nothing has to be waited for.
  listener.hear({ line: 'x', text: 'It is number one. ', to: 18, done: false });
  expect(lit.splice(0)).toEqual(['1 ']);
});

test('of several surfaces, only one is meant by a number, and a word has to be the only one', () => {
  const things = [
    { surface: 's', key: 'a', n: 1, name: 'Buy candles' },
    { surface: 't', key: 'b', n: 1, name: 'Sell candles' },
    { surface: 't', key: 'c', n: 2, name: 'Garden' },
  ];
  const at = text => known(things)(text).map(m => `${m.surface}${m.key}`).join(' ');
  expect(at('Number 1 is done.')).toBe('sa');
  expect(at('In the garden, number 1 is done.')).toBe('tc tb');
  expect(at('The candles.')).toBe('');
  // The same name on both is about both.
  expect(at.call(null, 'Sell candles.')).toBe('tb');
  expect(keys('January was cold.', [{ surface: 's', key: 'a', name: 'Jan' }, { surface: 't', key: 'b', name: 'Jan' }])).toBe('ab');
});

test('everything lights up once, when its last word begins, and never too early', () => {
  const lit = [];
  const listener = new Listener(({ key }) => lit.push(key));
  listener.among(named('To do', 'To do later', 'Team', 'Tea', 'Tea'));
  const hear = (text, to = text.length, done = false) => { listener.hear({ line: 'l', text, to, done }); return lit.splice(0).join(''); };
  expect(hear('The Tea')).toBe('');
  expect(hear('The Team is')).toBe('c');
  expect(hear('The Team is in the to do')).toBe('');
  expect(hear('The Team is in the to do ')).toBe('');
  expect(hear('The Team is in the to do later column')).toBe('b');
  // Things that change do not make it say everything again.
  listener.among(named('To do', 'To do later', 'Team', 'Tea', 'Tea', 'New'));
  expect(hear('The Team is in the to do later column')).toBe('');
  expect(hear('The Team is in the to do later column with tea', undefined, true)).toBe('de');
  const text = 'Tea and the team.';
  const said = to => { listener.hear({ line: 'm', text, to, done: true }); return lit.splice(0).join(''); };
  expect([said(0), said(3), said(3), said(11), said(16)]).toEqual(['', 'de', '', '', 'c']);
});

test('letter by letter, exactly that lights up which the finished text is about', () => {
  const lit = [], listener = new Listener(({ key, from }) => lit.push(`${key.trim()}@${from}`));
  let line = 0;
  const alike = (things, texts) => {
    listener.among(things);
    for (const text of texts) {
      line++;
      for (let i = 1; i <= text.length; i++) listener.hear({ line, text: text.slice(0, i), to: i, done: i === text.length });
      expect([text, lit.splice(0)]).toEqual([text, known(things)(text).map(({ key, from }) => `${key.trim()}@${from}`)]);
    }
  };
  alike(named('New York City', 'York'), ['New York City.', 'New York is far.', 'New York.', 'York, New York City and York.']);
  alike(named('Green tea latte', 'Green apple', 'Tea'), ['Green tea latte.', 'Green tea later.', 'Green tea. Latte.', 'A green apple with tea.']);
  alike(named('Jan', 'May', 'Will'), ['May was warm.', 'May I move it?', 'May it be so.', 'May then.', 'In May I moved it.', 'May. I moved it.', 'May']);
  alike(named('Release', 'Release 1.5'), ['Ship Release 1.5.', 'Ship Release 1.', 'Ship Release 1. Then 5.', 'Release 1.50.']);
  alike(named('St.', 'St. Louis'), ['Go to St. Louis.', 'Go to St. *Louis*.', 'Go to St. Mark.', 'Go to St.']);
  alike(named('Green Tea', 'Green Tea: Latte'), ['We chose Green Tea: Latte.', 'We chose Green Tea: hot.', 'Green Tea. Latte.']);
  alike(named('York', 'New York. A Guide'), ['Read New York. A Guide.', 'Read New York. A map.', 'York. A Guide.']);
  alike(named('Budget', 'Budget 1,200'), ['Budget 1,200.', 'Budget 1,200 and more.', 'Budget,1,200, ', 'Budget 1,2 and 3.', 'Budget 1,20.', 'Budget 1,2.']);
  alike(named('Budget', 'Budget 1,200,000 for May'), ['Budget 1,200,000 for May.', 'Budget 1,200,000.', 'Budget 1,200.']);
  alike(named('Budget', 'Budget 1'), ['Budget 1,200.', 'Budget 1.5.', 'Budget 1, then 2.', 'Budget 1.', 'Budget 1']);
  alike(named('May'), ['May *I* ask?', 'May **we** use it?', '**May** I?', '*May* was warm.', 'May *is* warm.']);
  const numbers = [1, 2, 5, 20, 21, 200].map(n => ({ surface: 's', key: `${n} `, n, name: '' }));
  alike(numbers, ['Number 1.5.', 'Number 1,200.', 'Number 1,5.', 'Number 1. Then 5.', 'Number 1, then 5.', '#1.5 is no thing, #2 is.', '#1.', 'Numbers 1, 2 and 5.', 'Numbers 1,2.', 'Numbers 1,200 and 2.', 'Numbers 1,200,000 and 2.', 'Numbers 1,200, and 2.', '#1,200,000.', 'Number 1,200,000.', 'Numbers 1,200,2.', 'Number twenty\none.', 'Number twenty-one.', 'Number twenty.']);
});

test('what the finished text is about', () => {
  const at = (text, names) => keys(text, named(...names));
  expect(at('Ship Release 1.5.', ['Release', 'Release 1.5'])).toBe('b');
  expect(at('Go to St. Louis.', ['St.', 'St. Louis'])).toBe('b');
  expect(at('Budget 1,200.', ['Budget', 'Budget 1,200'])).toBe('b');
  expect(['May *I* ask?', 'May **we** use it?', '**May** I?', 'May *was* warm.'].map(text => at(text, ['May']))).toEqual(['', '', '', 'a']);
  const things = [1, 2].map(n => ({ surface: 's', key: `${n}`, n, name: '' }));
  expect([keys('Numbers 1,200,000 and 2.', things), keys('Numbers 1,200, and 2.', things)]).toEqual(['', '']);
});

test('where a link leads is not said, and means nothing', () => {
  const things = named('Map', 'Garden');
  for (const [text, lit] of [
    ['The [map](https://garden.example) is here.', 'a'],
    ['The [map](https://garden.example/a "Garden") and the garden.', 'ab'],
    ['The [map](https://example.org/path_(more)/garden) is here.', 'a'],
    ['The [map](https://example.org/a_(b_(c))/garden) and the garden.', 'ab'],
    ['The [map](https://example.org/a_(b/garden) is here.\nThe garden is, too.', 'ab'],
    ['See https://example.org/garden?map=1 for the map.', 'a'],
    ['See https://example.org/path_(more)/garden for the map.', 'a'],
    ['The map (https://example.org/path) of the garden.', 'ab'],
    ['It is at https://garden.example.', 'b'],
    ['A list[0](garden) is no link.', 'b'],
  ]) {
    expect([text, keys(text, things)]).toEqual([text, lit]);
    // While it is being written, too.
    if (lit === 'a' && /^The \[/.test(text)) for (let end = 1; end < text.length; end++) expect(keys(text.slice(0, end), things)).not.toContain('b');
  }
  const [{ from, to }] = known(things)('A [link](https://garden.example/map) to the map.');
  expect([from, to]).toEqual([44, 47]);
});

test('a number ends with its line', () => {
  const things = [20, 21].map(n => ({ surface: 's', key: `${n}`, n, name: '' }));
  expect(keys('Number twenty\none.', things)).toBe('20');
});
