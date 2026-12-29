import { expect, test } from 'bun:test';
import { heading, kind } from './surface-title.js';

/** As much of a document as a heading needs. */
const doc = {
  createElement: tag => ({
    tag, textContent: '', children: [], attributes: {},
    append(child) { this.children.push(child); },
    setAttribute(name, value) { this.attributes[name] = value; },
  }),
};

test('every module has a word, and the space is called 3D', () => {
  expect(['board', 'chart', 'kanban', 'sketch', 'space'].map(kind)).toEqual(['board', 'chart', 'kanban', 'sketch', '3D']);
});

test('a module the page does not know yet shows under its own name', () => {
  expect(kind('timeline')).toBe('timeline');
  expect(kind(undefined)).toBe('');
});

test('the kind stands beside the title', () => {
  const h1 = heading({ title: 'Budget', module: 'chart' }, doc);
  expect([h1.tag, h1.textContent]).toEqual(['h1', 'Budget ']);
  expect(h1.children.map(c => [c.tag, c.className, c.textContent])).toEqual([['small', 'kind', 'chart']]);
  expect(h1.children[0].attributes['aria-label']).toBe('chart surface');
});

test('a surface without a title still says what kind it is', () => {
  const h1 = heading({ title: null, module: 'kanban' }, doc);
  expect(h1.textContent).toBe('');
  expect([h1.children[0].className, h1.children[0].textContent]).toEqual(['kind alone', 'kanban']);
});

test('a surface without a module gets a plain heading', () => {
  expect(heading({ title: 'Form' }, doc).textContent).toBe('Form');
  expect(heading({ title: 'Form' }, doc).children).toEqual([]);
});
