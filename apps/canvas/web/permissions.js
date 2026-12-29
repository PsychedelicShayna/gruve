// The Permissions part of the settings: what the assistant may do. One line for each kind of thing that a tool of it
// needs, the answers that were kept, and the way out when the file they are kept in cannot be read.
//
// The server says all of it and decides all of it: which lines there are, what they are called, which levels one can be
// set to, and the words for a kept answer. This shows that and carries a wish back, and what is shown changes only when
// the server says that it has changed. The page puts `section` into the sheet.

/**
 * The words of the menu for the levels. Which levels a line offers, and in which order, is the server's to say: one
 * that has no word here is shown under its own name.
 */
const WORDS = { ask: 'Ask', allow: 'Allow', deny: 'Never' };

let policy = null, send = () => false, draw = null, failure = '', desk = null;

/** The buttons of a part, which is a row or has rows. */
const buttons = part => [...part.children].flatMap(row => [row, ...row.children]).filter(node => node.tagName === 'BUTTON');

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
    [policy, failure] = [message, ''];
    draw?.();
    desk?.refresh?.();
  },

  /**
   * The connection is lost. What was shown may not hold for the server that answers next, so nothing of it stays to be
   * pressed until that one has said what holds.
   */
  lost() {
    policy = null;
    draw?.();
    desk?.refresh?.();
  },

  /**
   * The one line of the folded part: how the assistant stands to what it may do, and how many answers are kept. It says
   * nothing before the server has.
   */
  summary() {
    if (!policy) return '';
    const levels = (policy.kinds || []).map(line => line.level), count = level => levels.filter(one => one === level).length;
    const [asks, allows, never] = [count('ask'), count('allow'), count('deny')];
    const stand = !levels.length ? '' : asks === levels.length ? 'asks first' : allows === levels.length ? 'allows everything' : never === levels.length ? 'allows nothing'
      : [allows && `${allows} allowed`, asks && `${asks} asked`, never && `${never} never`].filter(Boolean).join(', ');
    const kept = (policy.remembered || []).length;
    return [policy.damaged ? 'cannot be read' : '', stand, kept ? `${kept} remembered` : ''].filter(Boolean).join(' · ');
  },

  mount(body, sheet) {
    desk = sheet;
    const damaged = h('div', 'controls-row permissions-damaged'), kinds = h('div'), kept = h('div'), failed = h('p', 'controls-error');
    failed.setAttribute('role', 'alert');
    body.append(damaged, kinds, kept, failed);
    let rows = [], built = null, every = null;
    /** The buttons of a part that each do one thing. "Forget all" is no place among them. */
    const single = part => buttons(part).filter(node => node !== every);
    /** Asks the server for a change. Nothing is shown as changed before it says so. */
    const ask = wish => { failed.textContent = failure = send({ type: 'permit', ...wish }) ? '' : 'The canvas is not running.'; };
    const level = kind => policy?.kinds.find(line => line.kind === kind)?.level;

    draw = () => {
      failed.textContent = failure;
      if (!policy) {
        [rows, built, damaged.hidden] = [[], null, true];
        damaged.replaceChildren();
        kept.replaceChildren();
        return kinds.replaceChildren(h('p', 'controls-note', 'Waiting for the canvas.'));
      }
      const lines = policy.kinds || [], answers = policy.remembered || [];
      // A button that was pressed with the keyboard is built anew below. The focus stays at its place.
      const held = [damaged, kept].find(part => part.contains?.(document.activeElement));
      const onEvery = Boolean(every) && document.activeElement === every;
      const place = held ? Math.max(single(held).indexOf(document.activeElement), 0) : -1;
      // Only while the file cannot be read: what is wrong with it, and the one way to start afresh.
      damaged.hidden = !policy.damaged;
      damaged.replaceChildren(...(policy.damaged ? [
        h('span', 'controls-label', 'The saved permissions cannot be read'),
        button('Reset permissions', () => ask({ do: 'reset' })),
        h('p', 'controls-note', `What you change here lasts until the canvas ends. Resetting goes back to what is allowed out of the box and saves again (${policy.damaged}).`),
      ] : []));

      // The lines are built again only when the server names other ones, so that the focus stays where it is.
      const shape = JSON.stringify(lines.map(({ kind, title, levels }) => [kind, title, levels]));
      if (shape !== built) {
        built = shape;
        rows = lines.map(({ kind, title, levels }) => sheet.field({
          kind: 'choice',
          label: title,
          options: levels.map(value => ({ value, label: WORDS[value] ?? value })),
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
      every = answers.length > 1 ? button('Forget all', () => answers.forEach(forget)) : null;
      if (every) {
        const all = h('div', 'controls-row permissions-kept');
        all.append(h('span'), every);
        kept.append(all);
      }
      if (held) {
        // From forgetting one, the focus never goes on to forgetting all: the next Enter would take every answer.
        const left = single(held).length ? single(held) : single(kept);
        const to = (onEvery && every) || left[Math.min(place, left.length - 1)];
        (to || body.closest?.('.controls-scroll'))?.focus({ preventScroll: true });
      }
    };
    draw();
    return draw;
  },
};

/** For `controls.section`. It stands above Runtime, which is the last part. */
permissions.section = { id: 'permissions', title: 'Permissions', order: 500, summary: () => permissions.summary(), mount: permissions.mount };
