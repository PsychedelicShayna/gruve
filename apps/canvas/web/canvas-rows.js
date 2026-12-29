// The rows of the settings' Canvas part: what this page can do that has no button of its own. Each is what
// `controls.row` takes. They are made from the parts they work with, which the page gives, so that nothing here needs a
// page. A hint names the key and, where there is one, the word that does the same without the sheet.

/**
 * `tools` are the tools of the canvas, `pictures` the export, `laser` the pointer, `home` the list of canvases and
 * `switcher` the button of the switcher as `navigation.js` gives it.
 */
export const canvasRows = ({ tools, pictures, laser, home, switcher }) => [
  {
    id: 'connect', label: 'Connect', order: 100,
    run: () => tools.toggle('connect'),
    state: () => (tools.active === 'connect' ? { on: true, detail: 'On · Alt+L' } : { detail: 'Draw a link yourself · Alt+L' }),
  },
  // The choice opens anew, also when it was open behind the sheet.
  { id: 'export', label: 'Export', detail: 'A picture, a web page or a drawing · Ctrl+E', order: 200, run: () => { pictures.close(); pictures.choose(); } },
  // The pointer is not in the dock, so this is its button: what it does and whether it is on are the pointer's own.
  {
    id: 'laser', label: 'Laser', order: 300,
    run: () => laser.button.run(),
    state: () => (laser.button.state().on ? { on: true, detail: 'On · Alt+P or say "laser off"' } : { detail: 'Point at something · Alt+P or say "laser"' }),
  },
  // Home lies under the sheet, which makes way for it like for the choice of the export.
  { id: 'home', label: 'Home', detail: 'Every canvas you have · the Home key or say "home"', order: 400, run: () => home.show() },
  // The switcher is not in the dock either. With nowhere to go from here it is no row, which is the switcher's own to say.
  {
    id: 'switcher', label: 'Switcher', order: 500,
    run: () => switcher.run(),
    state: () => ({ hidden: Boolean(switcher.state().hidden), detail: 'Where you can go from here · Alt+Down or say "switcher"' }),
  },
];
