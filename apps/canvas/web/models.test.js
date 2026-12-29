// The Model section, with a sheet that only keeps what it is given.
import { afterAll, expect, test } from 'bun:test';
import { models, rows, summary, told } from './models.js';

const page = globalThis.document;
globalThis.document = { createElement: () => ({ textContent: '', className: '', setAttribute() {} }) };
afterAll(() => { globalThis.document = page; });

const entry = (key, name, family, servings = ['standard']) => ({ key, name, family, offered: servings.length > 0, servings });
const choice = (entry, name, serving, effort, family = 'openai') => ({ entry, family, name, serving, effort, model: `p/${entry}`, label: `${name} · ${effort} thinking` });
const message = (more = {}) => ({
  type: 'models',
  known: true,
  now: choice('sol', 'Sol', 'fast', 'low'),
  next: null,
  entries: [
    entry('astra', 'Astra', 'openai', ['standard', 'fast', '900k', 'fast-900k']),
    entry('sol', 'Sol', 'openai', ['standard', 'fast', 'ultra']),
    entry('luna', 'Luna', 'openai'),
    entry('sonnet', 'Sonnet 5.6', 'claude', ['standard', 'fast']),
    entry('opus-5-5', 'Opus 5.5', 'claude', []),
  ],
  efforts: ['low', 'medium', 'high'],
  ...more,
});
const settings = (more = {}) => ({ values: { assistant: 'npi' }, capabilities: { saves: true, options: { model: { from: 'default', command: '--model NAME' } } }, ...more });

let sent = [], noticed = [], accepts = true, section = null, built = [];
const sheet = {
  settings: settings(),
  section: given => { section = given; },
  field(given) {
    const row = { ...given, hidden: false, shows: 0, show() { row.shows++; } };
    built.push(row);
    return row;
  },
};
models.start({ sheet, send: wish => accepts && Boolean(sent.push(wish)), notice: (text, duration) => noticed.push([text, duration]) });
const body = { children: [], append(...more) { body.children.push(...more); } };
const row = label => built.find(given => given.label === label);

test('the rows offer what the account has, and the filled ones are what runs', () => {
  const shown = rows(message());
  expect(shown.openai.map(one => one.label)).toEqual(['Astra', 'Sol', 'Luna']);
  expect(shown.claude).toEqual([{ value: 'sonnet', label: 'Sonnet 5.6' }]);
  expect(shown.missing).toBe('Not offered by this account: Opus 5.5.');
  expect(shown.servings.map(one => one.label)).toEqual(['Standard', 'Fast', 'Ultra-fast']);
  expect(shown.efforts.map(one => one.label)).toEqual(['Low', 'Medium', 'High']);
  expect(shown.chosen).toEqual({ entry: 'sol', serving: 'fast', effort: 'low' });
  // A model that is only served one way has no row to choose that in.
  expect(rows(message({ now: choice('luna', 'Luna', 'standard', 'low') })).servings).toEqual([]);
  expect(rows(message({ now: choice('astra', 'Astra', '900k', 'xhigh'), efforts: ['xhigh'] })).efforts).toEqual([{ value: 'xhigh', label: 'Extra high' }]);
  // Without a running model, what the next start uses is what is filled.
  const saved = { now: null, next: choice('sonnet', 'Sonnet 5.6', 'standard', 'medium', 'claude') };
  expect(rows(message({ ...saved, away: true })).chosen.entry).toBe('sonnet');
  expect(summary(message({ ...saved, away: true }))).toBe('Sonnet 5.6 · medium thinking');
  expect(told(message({ ...saved, away: true }), settings()).now).toBe('No assistant is running');
  // While the assistant is still asked, what is saved is not what runs, and nothing can be chosen yet.
  const asking = rows(message({ ...saved, known: false }));
  expect([asking.openai, asking.claude, asking.efforts, asking.missing, asking.chosen.entry]).toEqual([[], [], [], '', null]);
  expect(summary(message({ ...saved, known: false }))).toBe('');
  // It has told what runs before it has told its list: that is said, and nothing can be chosen, as the server refuses it.
  const early = rows(message({ known: false }));
  expect([early.openai, early.servings, early.efforts, early.chosen]).toEqual([[], [], [], { entry: null, serving: null, effort: null }]);
  expect(told(message({ known: false }), settings()).now).toBe('Sol · low thinking');
  // Gone in a run that saves nothing: a choice still counts for its return.
  const unsaved = settings({ capabilities: { saves: false, options: {} } });
  expect(told(message({ ...saved, next: null, away: true }), unsaved).note).toBe('A choice applies when the assistant starts again in this run.');
  // None is to run: a choice is for the next start where that is saved, and there is none to make where it is not.
  sheet.settings = settings({ values: { assistant: null } });
  expect(rows(message(saved)).chosen.entry).toBe('sonnet');
  sheet.settings = settings({ values: { assistant: null }, capabilities: { saves: false, options: {} } });
  const nothing = rows(message({ ...saved, known: false }));
  expect([nothing.openai, nothing.claude, nothing.efforts, nothing.chosen.entry]).toEqual([[], [], [], null]);
  sheet.settings = settings();
  // It runs something that it could not tell: the list is there, and nothing is filled.
  const untold = rows(message(saved));
  expect([untold.openai.length, untold.efforts, untold.chosen.entry]).toEqual([3, [], null]);
  expect(rows(null)).toEqual({ openai: [], claude: [], missing: '', servings: [], efforts: [], chosen: { entry: null, serving: null, effort: null } });
});

test('the first row says what runs, and the line under it what a choice is worth', () => {
  expect(told(message(), settings())).toEqual({ now: 'Sol · low thinking', note: '' });
  const flagged = settings({ capabilities: { saves: true, options: { model: { from: 'command-line', command: '--model p/luna' } } } });
  expect(told(message(), flagged).note).toBe('Started with --model p/luna. A choice here holds for this run; the next start uses the command line again.');
  expect(told(message(), settings({ capabilities: { saves: false, options: {} } })).note).toBe('Not saved: this run keeps no settings.');
  expect(told(message({ now: choice('sonnet', 'Sonnet 5.6', 'fast', 'medium', 'claude') }), settings()).note).toBe('Fast lasts for this run.');
  expect(told(message({ now: { ...choice(null, 'Other One', 'standard', 'low'), family: null } }), settings()).note).toBe('Other One is not on the list. Choosing one of these leaves it.');
  expect(told(message({ now: null }), settings())).toEqual({ now: 'Asking the assistant…', note: '' });
  const alone = settings({ values: { assistant: null } });
  expect(told(message({ now: null, next: choice('sol', 'Sol', 'standard', 'low') }), alone)).toEqual({ now: 'No assistant is running', note: 'A choice applies at the next start. The next start uses Sol · low thinking.' });
  expect(told(message({ now: null }), { ...alone, capabilities: { saves: false, options: {} } }).note).toBe('Nothing is saved in this run, so there is nothing to choose.');
});

test('the folded section says the choice in a word or two', () => {
  expect(summary(message())).toBe('Sol, fast · low thinking');
  expect(summary(message({ now: choice('luna', 'Luna', 'standard', 'off') }))).toBe('Luna · no thinking');
  expect(summary(message({ now: choice('astra', 'Astra', 'fast-900k', null) }))).toBe('Astra, fast 900k');
  expect(summary(message({ now: null }))).toBe('');
  expect(summary(null)).toBe('');
});

test('a click only wishes, and the filled choice moves when the server says so', async () => {
  expect(section.id).toBe('models');
  expect(models.hear({ type: 'settings' })).toBe(false);
  expect(models.hear(message())).toBe(true);
  // What runs is not a choice for later; when the assistant has gone, the line of the part is.
  expect(models.later).toBe(false);
  models.hear(message({ now: null, next: choice('luna', 'Luna', 'standard', 'low'), away: true }));
  expect([models.later, summary()]).toEqual([true, 'Luna · low thinking']);
  models.hear(message());
  expect(models.later).toBe(false);
  const update = section.mount(body, sheet);
  expect(built.map(given => given.label)).toEqual(['Now', 'OpenAI', 'Claude', 'Speed', 'Thinking']);
  expect(row('Now').read()).toBe('Sol · low thinking');
  expect(row('OpenAI').options.map(one => one.value)).toEqual(['astra', 'sol', 'luna']);
  expect([row('OpenAI').read(), row('Claude').read(), row('Speed').read(), row('Thinking').read()]).toEqual(['sol', 'sol', 'fast', 'low']);
  expect(section.summary()).toBe('Sol, fast · low thinking');

  row('Claude').write('sonnet');
  row('Thinking').write('high');
  row('Speed').write('ultra');
  expect(sent).toEqual([{ type: 'model', id: 1, entry: 'sonnet' }, { type: 'model', id: 2, effort: 'high' }, { type: 'model', id: 3, serving: 'ultra' }]);
  // Nothing has moved yet.
  expect(row('Claude').read()).toBe('sol');
  expect(models.now.entry).toBe('sol');

  let followed = 0;
  const end = models.watch(() => followed++);
  models.hear(message({ now: choice('luna', 'Luna', 'standard', 'medium'), note: 'Luna · medium thinking' }));
  expect([row('OpenAI').read(), row('Thinking').read(), followed]).toEqual(['luna', 'medium', 1]);
  expect(row('Speed').hidden).toBe(true);
  expect(row('Claude').hidden).toBe(false);
  expect(noticed).toEqual([['Luna · medium thinking', 2500]]);
  end();
  // The sheet asks the section again whenever the settings change.
  const before = row('Now').shows;
  update();
  expect(row('Now').shows).toBe(before + 1);
});

test('whoever chose hears what came of it, and only the last wish may say that it failed', async () => {
  const error = body.children.at(-1);
  const refused = models.choose({ entry: 'opus-5-5' });
  expect(models.hear({ type: 'models', reply: sent.at(-1).id, error: 'Opus 5.5 is not offered by this account.' })).toBe(true);
  expect(await refused.catch(problem => problem)).toBe('Opus 5.5 is not offered by this account.');
  // An answer is no news about the models.
  expect(models.now.entry).toBe('luna');
  const taken = models.choose({ effort: 'harder' });
  models.hear({ type: 'models', reply: sent.at(-1).id });
  expect(await taken).toBeUndefined();

  row('OpenAI').write('astra');
  const first = sent.at(-1).id;
  row('OpenAI').write('sol');
  models.hear({ type: 'models', reply: first, error: 'An older answer.' });
  await Promise.resolve();
  expect(error.textContent).toBe('');
  models.hear({ type: 'models', reply: sent.at(-1).id, error: 'Sol is not offered by this account.' });
  await new Promise(done => queueMicrotask(done));
  await Promise.resolve();
  expect(error.textContent).toBe('Sol is not offered by this account.');

  accepts = false;
  expect(await models.choose({ entry: 'sol' }).catch(problem => problem)).toBe('The canvas is not running.');
});
