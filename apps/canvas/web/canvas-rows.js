// The rows of the settings' Canvas part: what this page can do that has no button of its own. Another part adds its row
// with one call of `controls.row`, from its own file.
import { controls } from './controls.js';
import { pictures } from './export.js';
import { tools } from './tools.js';

controls.row({
  id: 'connect', label: 'Connect', order: 100,
  run: () => tools.toggle('connect'),
  state: () => (tools.active === 'connect' ? { on: true, detail: 'On · Alt+L' } : { detail: 'Draw a link yourself · Alt+L' }),
});
// The choice opens anew, also when it was open behind the sheet.
controls.row({ id: 'export', label: 'Export', detail: 'A picture, a web page or a drawing · Ctrl+E', order: 200, run: () => { pictures.close(); pictures.choose(); } });
