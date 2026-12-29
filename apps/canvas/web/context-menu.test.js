// Run with `bun test web`. The menu itself needs a page; what it decides does not.
import { expect, test } from 'bun:test';
import { chosenBy, contextMenu, gather, place } from './context-menu.js';

test('the rows of every offer come one after the other, under the first head', () => {
  const copy = () => {}, frame = () => {};
  const offers = [
    point => (point.node ? { head: 'Form', items: [{ label: 'Copy as a picture', act: copy }] } : null),
    () => ({ items: [{ label: 'Frame it', act: frame }] }),
    () => ({ head: 'Nothing', items: [] }),
  ];
  expect(gather({ node: { thing: 'form' } }, offers)).toEqual({ head: 'Form', items: [{ label: 'Copy as a picture', act: copy }, { label: 'Frame it', act: frame }] });
  expect(gather({ node: null }, offers)).toEqual({ head: '', items: [{ label: 'Frame it', act: frame }] });
  expect(gather({ node: null }, [() => null]).items).toEqual([]);
});

test('the first row is under the pointer, and the menu stays inside the window', () => {
  const window = [1440, 900];
  const [left, top] = place([700, 400], 2, window);
  // The first row begins below the padding and the head, and is 48 high.
  expect([700 - left > 0 && 700 - left < 248, 400 - (top + 8 + 34)]).toEqual([true, 24]);
  expect(place([700, 400], 2, window, false)[1]).toBe(400 - 8 - 24);
  // In a corner it moves in, by the edge that every side keeps.
  expect(place([1435, 400], 2, window)[0]).toBe(1440 - 248 - 12);
  // At the bottom it lies above the pointer, so that no other row than the first is ever under it.
  expect(place([700, 850], 2, window)[1]).toBe(850 - (16 + 34 + 96) - 4);
  expect(place([700, 895], 2, window)[1] + 16 + 34 + 96).toBeLessThan(895);
  expect(place([2, 3], 2, window)).toEqual([12, 12]);
});

test('a number chooses a row only from the empty field of the words', () => {
  const composer = { value: '' };
  globalThis.document = { activeElement: composer };
  expect(chosenBy({ key: '1' }, 2, composer)).toBe(0);
  expect(chosenBy({ key: '2' }, 2, composer)).toBe(1);
  expect(chosenBy({ key: '3' }, 2, composer)).toBe(null);
  expect(chosenBy({ key: 'a' }, 2, composer)).toBe(null);
  expect(chosenBy({ key: '1', ctrlKey: true }, 2, composer)).toBe(null);
  composer.value = 'card ';
  expect(chosenBy({ key: '1' }, 2, composer)).toBe(null);
  composer.value = '';
  globalThis.document = { activeElement: { value: '' } };
  expect(chosenBy({ key: '1' }, 2, composer)).toBe(null);
});

test('under something that lies over the canvas no menu opens, and the browser\'s own stays away where one would', () => {
  const page = globalThis.document, listen = globalThis.addEventListener;
  let open, layers = [{ dataset: { layer: '40' } }];
  globalThis.addEventListener = () => {};
  globalThis.document = { querySelectorAll: () => layers };
  try {
    contextMenu.start({ menu: offer => { open = offer; } });
    const back = contextMenu.add(point => (point.node ? { head: 'Form', items: [{ label: 'Copy as a picture', act() {} }] } : null));
    // The line "The picture is ready." is such a thing. A right click on a card says that it took the click.
    expect([open({ node: { thing: 'form' }, screen: [10, 10] }), contextMenu.open]).toEqual([true, false]);
    // On empty ground there is nothing this menu would have offered, so the click is not its own.
    expect(open({ node: null, screen: [10, 10] })).toBe(false);
    layers = [];
    expect(open({ node: null, screen: [10, 10] })).toBe(false);
    back();
  } finally {
    globalThis.document = page;
    globalThis.addEventListener = listen;
  }
});
