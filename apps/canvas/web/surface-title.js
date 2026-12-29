// The heading of a surface: its title, and beside it a quiet word for the kind of surface it is.

/** What each module is called on the page. The server's name for it is the fallback, so a new module still shows. */
const KINDS = { board: 'board', chart: 'chart', kanban: 'kanban', sketch: 'sketch', space: '3D' };

/** The word for a module, or nothing when the surface has no module. */
export function kind(module) {
  return KINDS[module] ?? (typeof module === 'string' ? module.trim() : '');
}

/** One heading per surface, also for a surface without a title: the kind is then all it says. */
export function heading({ title, module }, doc = document) {
  const h1 = doc.createElement('h1');
  const word = kind(module);
  // The space lets the line break before the kind, and keeps the two apart when the heading is read as text.
  h1.textContent = title && word ? `${title} ` : title ?? '';
  if (word) {
    const label = Object.assign(doc.createElement('small'), { className: title ? 'kind' : 'kind alone', textContent: word });
    label.setAttribute('aria-label', `${word} surface`);
    h1.append(label);
  }
  return h1;
}
