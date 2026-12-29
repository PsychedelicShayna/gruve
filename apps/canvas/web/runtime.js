// The Runtime part of the settings: everything the command line has. What can change is changed here, and what only
// the command line sets is shown together with the option that sets it.
import { controls } from './controls.js';

const VOICES = [{ value: 'off', label: 'Off' }, { value: 'phonon', label: 'Phonon' }];

controls.section({
  id: 'runtime',
  title: 'Runtime',
  order: 900,
  /** What runs now, in a line: who answers and how long it thinks, whether it speaks, and where the page is. */
  summary({ values }) {
    const voice = values.voice && values.voice !== 'off' ? `voice ${values.voice}` : 'no voice';
    const who = values.assistant === null ? ['no assistant'] : [values.model, values.thinking];
    return [...who, voice, `port ${values.port}`].filter(Boolean).join(' · ');
  },
  mount(body, { field }) {
    const rows = [
      field({ kind: 'text', label: 'Model', key: 'model', placeholder: 'The one NeoPi is set to' }),
      field({ kind: 'choice', label: 'Thinking', key: 'thinking' }),
      field({ kind: 'choice', label: 'Voice', key: 'voice', options: VOICES }),
      field({ kind: 'text', label: 'Port', key: 'port' }),
      field({ kind: 'info', label: 'Canvas file', key: 'file', empty: 'Nothing is saved' }),
      field({ kind: 'info', label: 'Assistant', key: 'assistant', empty: 'None' }),
      field({ kind: 'info', label: 'Page files', key: 'web', empty: 'Built in' }),
    ];
    const kept = document.createElement('p');
    kept.className = 'controls-note controls-kept';
    body.append(...rows, kept);
    return state => {
      for (const row of rows) row.show(state);
      const { saves, file } = state.capabilities;
      kept.textContent = saves ? `Kept in ${file}` : file ? `${file} cannot be read, so nothing is kept.` : 'This run keeps no settings.';
    };
  },
});
