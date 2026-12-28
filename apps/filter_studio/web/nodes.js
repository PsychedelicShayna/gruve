'use strict';

function pythonWorkspace({ api, h, $, addStage, revision, saved }) {
  const post = (action, data = {}) => api('POST', '/api/node/' + action, data);
  const dialog = h('dialog', { id: 'pythonDialog', 'aria-label': 'Python Node' });
  const button = (text, onclick, primary = false) => h('button', { class: 'btn' + (primary ? ' primary' : ''), text, onclick });
  const name = h('input', { class: 'in', placeholder: 'node-name.py', 'aria-label': 'Node filename' });
  const list = h('select', { class: 'sl', 'aria-label': 'Open Python node' });
  const code = h('textarea', { spellcheck: 'false', wrap: 'off', 'aria-label': 'Python source' });
  const paint = h('pre', { 'aria-hidden': 'true' });
  const sample = h('textarea', { 'aria-label': 'Sample text', value: 'Um, please remind me to water the plants.' });
  const output = h('pre', { 'aria-live': 'polite' });
  const error = h('div', { class: 'pyError', role: 'alert' });
  const state = h('span');
  const save = button('Save node', publish, true);
  const add = button('Add to chain', () => {
    dialog.close();
    addStage(stage);
  });
  const run = button('Try sample', preview);
  let stage, original, starter, choices, busy = false;
  const dirty = () => code.value !== original || (!stage && name.value !== '');
  function discard() {
    if (author.working) error.textContent = 'Stop the agent before leaving this draft.';
    return !busy && !author.working && ((!dirty() && !author.blocked) || confirm('Discard unsaved Python edits?'));
  }
  const row = (...kids) => h('div', { class: 'pyRow' }, kids);
  const author = nodeAuthor({ api, h, button, row, code, highlight, error, dirty: () => code.value !== original, update });
  dialog.onclose = author.close;
  const create = button('New', () => choose(null));
  const clone = button('Clone', () => {
    author.reset();
    name.value = (name.value || 'node.py').replace(/\.py$/, '') + '-copy.py';
    stage = null;
    original = starter;
    list.value = '';
    update();
    name.select();
  });
  const editor = h('section', { class: 'pyEdit' }, row(name, state, save, add),
    h('div', { class: 'pyCode' }, paint, code),
    row(run, 'Samples run in isolation without keys, network or companion files. Saved scripts have normal access.'),
    h('div', { class: 'pySamples' }, h('label', {}, 'Sample text', sample), h('label', {}, 'Output', output)));
  dialog.append(row(h('strong', {}, 'Python Node'), list, create, clone,
    button('Close', () => { if (discard()) dialog.close(); })), error, h('div', { class: 'pyBody' }, editor, author.panel));
  document.body.append(dialog);

  function update() {
    name.readOnly = !!stage;
    author.setBusy(busy);
    const blocked = busy || author.blocked;
    save.disabled = blocked || !dirty();
    add.disabled = blocked || !stage || dirty();
    clone.disabled = list.disabled = create.disabled = run.disabled = blocked;
    state.textContent = dirty() ? 'Unsaved' : stage ? 'Saved' : 'New draft';
  }
  function highlight() {
    const source = code.value + '\n';
    const tokens = /#[^\n]*|'''[\s\S]*?'''|"""[\s\S]*?"""|'(?:\\.|[^'\\\n])*'|"(?:\\.|[^"\\\n])*"|\b(?:def|class|from|import|as|for|in|while|if|elif|else|try|except|finally|raise|return|yield|with|assert|and|or|not|is|pass|break|continue|lambda|True|False|None|async|await|\d+)\b|\b\w+(?=\()/g;
    paint.replaceChildren();
    let start = 0;
    for (const match of source.matchAll(tokens)) {
      const text = match[0], end = match.index + text.length;
      const kind = text[0] === '#' ? 'comment' : /['"]/.test(text[0]) ? 'string' : source[end] === '(' ? 'call' : 'keyword';
      paint.append(source.slice(start, match.index), h('span', { class: kind, text }));
      start = end;
    }
    paint.append(source.slice(start));
    sync();
    update();
  }
  function sync() { paint.scrollTo(code.scrollLeft, code.scrollTop); }
  code.onscroll = sync;
  code.oninput = highlight;
  name.oninput = update;
  dialog.oncancel = e => { if (!discard()) e.preventDefault(); };
  window.addEventListener('beforeunload', e => {
    if (dialog.open && (dirty() || author.blocked)) { e.preventDefault(); e.returnValue = ''; }
  });
  dialog.onkeydown = e => {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') { e.preventDefault(); save.click(); }
    if (e.target === code && e.key === 'Enter' && !e.shiftKey) {
      const line = code.value.slice(0, code.selectionStart).split('\n').pop();
      e.preventDefault();
      document.execCommand('insertText', false, '\n' + line.match(/^ */)[0] + (line.trimEnd().endsWith(':') ? '    ' : ''));
    }
  };
  async function work(fn) {
    if (busy) return;
    busy = true;
    error.textContent = '';
    update();
    try { await fn(); } catch (err) { error.textContent = err.message; }
    finally { busy = false; update(); }
  }
  function selectStage() { list.value = stage ? String(choices.findIndex(s => s.name === stage.name && s.type === stage.type)) : ''; }
  function options(nodes) {
    choices = nodes;
    list.replaceChildren(h('option', { value: '', text: 'New Python node' }), ...nodes.map((s, i) => h('option', { value: String(i), text: s.name })));
  }
  async function load(next) {
    const source = next ? (await post('open', { stage: next })).source : starter;
    stage = next;
    author.reset();
    selectStage();
    name.value = stage?.name || '';
    original = code.value = source;
    output.textContent = '';
    highlight();
    (stage ? code : name).focus();
  }
  function choose(next) {
    selectStage();
    if (discard()) work(() => load(next));
  }
  list.onchange = () => choose(choices[list.value]);
  function open(next) {
    dialog.showModal();
    work(async () => {
      const data = await post('list');
      starter = data.source;
      options(data.nodes);
      await load(next);
    });
  }
  function publish() {
    work(async () => {
      const source = code.value;
      const filename = name.value.trim();
      if (!filename) throw Error('Give this node a name.');
      if (stage && !confirm('Replace ' + stage.name + ' in every chain that uses it, including active chains?')) return;
      const result = await post('save', { revision: revision(), original, stage: stage || null, source,
        name: filename.endsWith('.py') ? filename : filename + '.py' });
      saved(result.doc, result.changed);
      if (!stage) options([...choices, result.stage]);
      stage = result.stage;
      original = source;
      name.value = stage.name;
      selectStage();
    });
  }
  function preview() {
    work(async () => {
      output.textContent = '';
      const result = await post('try', { source: code.value, sample: sample.value });
      output.textContent = result.skipped ? 'Skipped offline' : result.output || 'No output';
      error.textContent = [result.exit ? 'Exit ' + result.exit : '', result.stderr].filter(Boolean).join('\n');
    });
  }
  return { open };
}
