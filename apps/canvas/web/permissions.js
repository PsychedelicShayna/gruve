// The Permissions part of the settings: what the assistant may do. One line for each kind of thing that a tool of it
// needs, the answers that were kept, and the way out when the file they are kept in cannot be read.
//
// The server says all of it and decides all of it: which lines there are, what they are called, which levels one can be
// set to, and the words for a kept answer. This shows that and carries a wish back, and what is shown changes only when
// the server says that it has changed. The page puts `section` into the sheet.

/** The levels in the words of the menu. Which of them a line offers is the server's to say. */
const LEVELS = [{ value: 'ask', label: 'Ask' }, { value: 'allow', label: 'Allow' }, { value: 'deny', label: 'Never' }];

let policy = null, send = () => false, draw = null;

function h(tag, className, text = '') {
  const node = document.createElement(tag);
  if (className) node.className = className;
  node.textContent = text;
  return node;
}

function button(text, run) {
  const node = h('button', 'controls-pill', text);
  node.type = 'button';
  node.addEventListener('click', run);
  return node;
}

export const permissions = {
  /** What the server says about the permissions. `by` sends a message to it. */
  hear(message, by) {
    if (message.type !== 'permissions') return;
    if (by) send = by;
    policy = message;
    draw?.();
  },

  mount(body, sheet) {
    const damaged = h('div', 'controls-row permissions-damaged'), kinds = h('div'), kept = h('div'), failed = h('p', 'controls-error');
    failed.setAttribute('role', 'alert');
    body.append(damaged, kinds, kept, failed);
    let rows = [], built = null;
    /** Asks the server for a change. Nothing is shown as changed before it says so. */
    const ask = wish => { failed.textContent = send({ type: 'permit', ...wish }) ? '' : 'The canvas is not running.'; };
    const level = kind => policy.kinds.find(line => line.kind === kind)?.level;

    draw = () => {
      if (!policy) return;
      const lines = policy.kinds || [], answers = policy.remembered || [];
      // Only while the file cannot be read: what is wrong with it, and the one way to start afresh.
      damaged.hidden = !policy.damaged;
      damaged.replaceChildren(...(policy.damaged ? [
        h('span', 'controls-label', 'The saved permissions cannot be read'),
        button('Reset permissions', () => ask({ do: 'reset' })),
        h('p', 'controls-note', `Only painting is allowed and nothing is saved until you reset (${policy.damaged}).`),
      ] : []));

      // The lines are built again only when the server names other ones, so that the focus stays where it is.
      const shape = JSON.stringify(lines.map(({ kind, title, levels }) => [kind, title, levels]));
      if (shape !== built) {
        built = shape;
        rows = lines.map(({ kind, title, levels }) => sheet.field({
          kind: 'choice',
          label: title,
          options: LEVELS.filter(({ value }) => levels.includes(value)),
          read: () => level(kind),
          write: to => ask({ do: 'grant', kind, level: to }),
        }));
        kinds.replaceChildren(...(rows.length ? rows : [h('p', 'controls-note', 'The assistant has nothing it would need a permission for.')]));
      }
      for (const row of rows) row.show(sheet.settings);

      const forget = ({ operation, resource }) => ask({ do: 'forget', operation, resource });
      kept.replaceChildren(...(answers.length ? answers.map(answer => {
        const row = h('div', 'controls-row permissions-kept');
        row.append(h('span', 'controls-value', `${answer.allow ? 'always' : 'never'}: ${answer.text}`), button('Forget', () => forget(answer)));
        return row;
      }) : [h('p', 'controls-note permissions-none', 'No answer is remembered.')]));
      if (answers.length > 1) {
        const all = h('div', 'controls-row permissions-kept');
        all.append(h('span'), button('Forget all', () => answers.forEach(forget)));
        kept.append(all);
      }
    };
    draw();
    return draw;
  },
};

/** For `controls.section`. */
permissions.section = { id: 'permissions', title: 'Permissions', order: 500, mount: permissions.mount };
