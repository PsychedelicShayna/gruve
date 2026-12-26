'use strict';

function nodeAuthor({ api, h, button, row, code, highlight, error }) {
  const post = (action, data) => api('POST', '/api/chat/' + action, data || {});
  const model = h('input', { class: 'in', value: 'author', list: 'pyModels', 'aria-label': 'Model or role' });
  const models = h('datalist', { id: 'pyModels' });
  const log = h('div', { class: 'pyLog', role: 'log' });
  const status = h('span', { role: 'status' });
  const message = h('textarea', { rows: 4, placeholder: 'Describe what the node should do…', 'aria-label': 'Message' });
  const send = button('Send', submit, true);
  const stop = button('Stop', () => end(false));
  const conflict = h('div', { class: 'pyConflict', hidden: true }, 'Your edits differ from the agent’s draft. ',
    button('Keep mine', () => resolve(false)), button('Use agent draft', () => resolve(true)));
  const panel = h('aside', { class: 'pyChat' }, row('Model or role', model, models), log, conflict, message, row(status, stop, send));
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
    if (!loadingModels) {
      loadingModels = true;
      post('models').then(data => {
        for (const value of data.models) models.append(h('option', { value }));
      }).catch(err => { loadingModels = false; showError(err); });
    }
  }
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
      if (working) setTimeout(() => poll(key), 300);
    } catch (err) { if (key === chat) { showError(err); end(false); } }
  }
  async function submit() {
    const text = message.value;
    if (!text.trim()) return;
    baseline = code.value;
    state(true);
    error.textContent = '';
    try {
      const result = await post('send', { chat, model: model.value || 'author', source: baseline, message: text });
      chat = result.chat;
      if (message.value === text) message.value = '';
      turn = h('p');
      log.append(h('p', { class: 'pyUser', text }), turn);
      state(true);
      poll(chat);
    } catch (err) { showError(err); state(false); }
  }
  message.onkeydown = e => {
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); send.click(); }
  };
  return { panel, reset, close: () => end(true), get working() { return working; } };
}
