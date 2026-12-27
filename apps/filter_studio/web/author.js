'use strict';

function nodeAuthor({ api, h, button, row, code, highlight, error, dirty, update }) {
  const post = (action, data) => api('POST', '/api/chat/' + action, data || {});
  const model = h('input', { class: 'in', placeholder: 'Default model', list: 'pyModels', 'aria-label': 'Model or role' });
  const models = h('datalist', { id: 'pyModels' });
  let available = [], preferred = '';
  const log = h('div', { class: 'pyLog', role: 'log' });
  const status = h('span', { role: 'status' });
  const message = h('textarea', { rows: 4, placeholder: 'Describe what the node should do…', 'aria-label': 'Message' });
  const send = button('Send', submit, true);
  const stop = button('Stop', () => end(false));
  const proposal = h('pre', { class: 'pyProposal', hidden: true, tabindex: '0', 'aria-label': 'Agent draft preview' });
  const mine = button('Keep mine', () => resolve(false));
  const theirs = button('Use agent draft', () => resolve(true));
  const conflict = h('div', { class: 'pyConflict', hidden: true }, 'Your edits are in the editor. Compare them with the draft above.', row(mine, theirs));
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
  const panel = h('aside', { class: 'pyChat' }, row('Model or role', model, models), log, proposal, conflict, refs, message, row(status, stop, send));
  let chat, cursor, working, baseline, incoming, turn, loadingModels, lastAccepted;
  let generation = 0;
  const activity = { write_node: 'Writing draft…', read_reference: 'Reading reference…', try_node: 'Trying sample…' };
  function state(active, task) {
    working = active;
    status.textContent = active ? activity[task] || 'Working…' : !conflict.hidden ? 'Review draft' : chat ? 'Ready' : 'New conversation';
    model.disabled = active;
    mine.disabled = theirs.disabled = active;
    stop.disabled = !active;
    if (!active && conflict.hidden) showProposal();
    update();
  }
  function showProposal(text) {
    proposal.hidden = text === undefined;
    proposal.textContent = text || '';
    if (conflict.hidden) proposal.scrollTop = proposal.scrollHeight;
  }
  function resolve(accept) {
    if (accept) {
      code.value = incoming;
      lastAccepted = baseline = code.value;
      highlight();
    }
    showProposal();
    conflict.hidden = true;
    state(working);
  }
  function end(clear) {
    generation++;
    const key = chat;
    chat = null;
    cursor = 0;
    state(false);
    if (clear) {
      log.replaceChildren(h('p', {}, 'I can read GRUVE source, nodes and prompts, edit this draft and try samples. Only you can save it.'));
      message.value = '';
      conflict.hidden = true;
      lastAccepted = null;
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
          else if (code.value !== incoming) {
            conflict.hidden = false;
            showProposal(incoming);
            proposal.scrollTop = 0;
          } else resolve(false);
        }
      }
      if (conflict.hidden && result.preview) showProposal(result.preview);
      if (result.events.length) log.scrollTop = log.scrollHeight;
      state(result.working, result.activity);
      if (result.ended) end(false);
      if (working) setTimeout(() => poll(key), 300);
    } catch (err) { if (key === chat) { showError(err); end(false); } }
  }
  async function submit() {
    const text = message.value;
    if (working || !text.trim()) return;
    const request = generation;
    const source = code.value;
    baseline = !dirty() || lastAccepted === source ? source : null;
    state(true);
    error.textContent = '';
    try {
      const selected = [...prompts.querySelectorAll(':checked')].map(box => box.value);
      const attached = await Promise.all([...files.files].map(async file => ({ name: file.name, text: await file.text() })));
      if (request !== generation) return;
      const result = await post('send', { chat, model: model.value.trim() || preferred, source, prompts: selected, files: attached, message: text });
      if (request !== generation) {
        // Stop may have happened before the new conversation had a key.
        if (result.chat) await post('stop', { chat: result.chat });
        return;
      }
      if (result.ended) {
        end(false);
        error.textContent = 'NeoPi exited. Send again to start a new conversation with this message.';
        return;
      }
      chat = result.chat;
      model.value = result.model;
      clearReferences();
      if (message.value === text) message.value = '';
      turn = h('p');
      log.append(h('p', { class: 'pyUser', text: [text, ...selected, ...attached.map(file => file.name)].join('\n') }), turn);
      state(true);
      poll(chat);
    } catch (err) {
      if (request === generation) { showError(err); state(false); }
    }
  }
  message.onkeydown = e => {
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); send.click(); }
  };
  window.addEventListener('pagehide', () => { if (chat || working) end(false); });
  return {
    panel, reset, close: () => end(true),
    setBusy(busy) { send.disabled = busy || working || !conflict.hidden; },
    get working() { return working; },
    get blocked() { return working || !conflict.hidden; }
  };
}
