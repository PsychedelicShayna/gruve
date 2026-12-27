'use strict';

function nodeAuthor({ api, h, button, row, code, highlight, error, dirty }) {
  const post = (action, data) => api('POST', '/api/chat/' + action, data || {});
  const model = h('input', { class: 'in', placeholder: 'Default model', list: 'pyModels', 'aria-label': 'Model or role' });
  const models = h('datalist', { id: 'pyModels' });
  let available = [], preferred = '';
  const log = h('div', { class: 'pyLog', role: 'log' });
  const status = h('span', { role: 'status' });
  const message = h('textarea', { rows: 4, placeholder: 'Describe what the node should do…', 'aria-label': 'Message' });
  const send = button('Send', submit, true);
  const stop = button('Stop', () => end(false));
  const conflict = h('div', { class: 'pyConflict', hidden: true }, 'Your edits differ from the agent’s draft. ',
    button('Keep mine', () => resolve(false)), button('Use agent draft', () => resolve(true)));
  const files = h('input', { type: 'file', multiple: true, 'aria-label': 'Attach text files' });
  const search = h('input', { type: 'search', class: 'in', placeholder: 'Find a preset prompt' });
  const prompts = h('div', { class: 'pyPrompts' });
  const summary = h('summary', {}, 'References');
  const refs = h('details', { class: 'pyRefs' }, summary, search, prompts, files);
  search.oninput = () => {
    const query = search.value.toLowerCase();
    for (const label of prompts.children) label.hidden = !label.textContent.toLowerCase().includes(query);
  };
  refs.onchange = () => { summary.textContent = `References (${files.files.length + prompts.querySelectorAll(':checked').length})`; };
  function clearReferences() {
    files.value = '';
    search.value = '';
    for (const box of prompts.querySelectorAll('input[type="checkbox"]')) box.checked = false;
    search.oninput();
    refs.open = false;
    summary.textContent = 'References';
  }
  const panel = h('aside', { class: 'pyChat' }, row('Model or role', model, models), log, conflict, refs, message, row(status, stop, send));
  let chat, cursor, working, baseline, incoming, turn, loadingModels;
  function state(active) {
    working = active;
    status.textContent = active ? 'Working…' : chat ? 'Ready' : 'New conversation';
    model.disabled = active;
    send.disabled = active || !conflict.hidden;
    stop.disabled = !active || !chat;
  }
  function resolve(accept) {
    if (accept) { code.value = incoming; highlight(); }
    baseline = incoming;
    conflict.hidden = true;
    state(working);
  }
  function end(clear) {
    const key = chat;
    chat = null;
    cursor = 0;
    state(false);
    if (clear) {
      log.replaceChildren(h('p', {}, 'I can read GRUVE source, nodes and prompts, edit this draft and try samples. Only you can save it.'));
      message.value = '';
      conflict.hidden = true;
      state(false);
    } else log.append(h('p', {}, 'Conversation stopped.'));
    if (key) post('stop', { chat: key }).catch(showError);
  }
  function showError(err) { error.textContent = err.message; }
  function reset() {
    end(true);
    clearReferences();
    post('prompts').then(({ prompts: paths }) => prompts.replaceChildren(...paths.map(path =>
      h('label', {}, h('input', { type: 'checkbox', value: path }), path)))).catch(showError);
    if (!loadingModels) {
      loadingModels = true;
      post('models').then(data => {
        available = data.models;
        preferred = data.default;
        model.placeholder = preferred;
        if (!model.value && !working && !chat) model.value = preferred;
        suggest();
      }).catch(err => { loadingModels = false; showError(err); });
    }
  }
  function suggest() {
    const query = model.value === preferred ? '' : model.value.trim().toLowerCase();
    const matches = available.filter(value => value.toLowerCase().includes(query)).slice(0, 60);
    models.replaceChildren(...matches.map(value => h('option', { value })));
  }
  model.oninput = suggest;
  model.onchange = () => { if (chat) end(false); };
  async function poll(key) {
    if (key !== chat) return;
    try {
      const result = await post('poll', { chat, cursor });
      if (key !== chat) return;
      for (const event of result.events) {
        cursor++;
        if (event.error) log.append(h('p', { class: 'pyError', text: event.error }));
        if (event.text) turn.append(event.text);
        if (event.source !== undefined) {
          incoming = event.source;
          if (code.value === baseline) resolve(true);
          else conflict.hidden = false;
        }
      }
      if (result.events.length) log.scrollTop = log.scrollHeight;
      state(result.working);
      if (result.ended) end(false);
      if (working) setTimeout(() => poll(key), 300);
    } catch (err) { if (key === chat) { showError(err); end(false); } }
  }
  async function submit() {
    const text = message.value;
    if (!text.trim()) return;
    const source = code.value;
    baseline = dirty() ? null : source;
    state(true);
    error.textContent = '';
    try {
      const selected = [...prompts.querySelectorAll(':checked')].map(box => box.value);
      const attached = await Promise.all([...files.files].map(async file => ({ name: file.name, text: await file.text() })));
      const result = await post('send', { chat, model: model.value.trim() || preferred, source, prompts: selected, files: attached, message: text });
      chat = result.chat;
      model.value = result.model;
      clearReferences();
      if (message.value === text) message.value = '';
      turn = h('p');
      log.append(h('p', { class: 'pyUser', text: [text, ...selected, ...attached.map(file => file.name)].join('\n') }), turn);
      state(true);
      poll(chat);
    } catch (err) { showError(err); state(false); }
  }
  message.onkeydown = e => {
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); send.click(); }
  };
  window.addEventListener('pagehide', () => { if (chat) end(false); });
  return { panel, reset, close: () => end(true), get working() { return working; } };
}
