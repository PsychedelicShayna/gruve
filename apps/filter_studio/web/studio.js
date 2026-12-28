// Filter Studio: edit one dictation filter as a linear chain of steps.
// The transcript enters at the Transcript capsule, runs through every step in order, and leaves either at the
// paste destination (the active input method) or at an endpoint script that takes over delivery.
// The chain preview only runs built-ins. The Python workspace runs samples on request.
// The DOM is built with textContent and createElement only; no HTML strings, no inline handlers.
(() => {
'use strict';

/* ───────────── small helpers ───────────── */
const $ = id => document.getElementById(id);
const SVGNS = 'http://www.w3.org/2000/svg';
const [TOKEN, START] = location.hash.slice(1).split('/');
const MAXSTR = 16384;
const MAXSTEPS = 128;
const DEFAULT_SAMPLE = '  okay so   remind me to water the plants tomorrow  ';

function h(tag, props, ...kids) {
  const el = document.createElement(tag);
  if (props) for (const k of Object.keys(props)) {
    const v = props[k];
    if (v == null || v === false) continue;
    if (k === 'class') el.className = v;
    else if (k === 'text') el.textContent = v;
    else if (k.startsWith('on')) el.addEventListener(k.slice(2), v);
    else if (k === 'value' || k === 'disabled' || k === 'selected' || k === 'maxLength' || k === 'rows') el[k] = v;
    else el.setAttribute(k, v === true ? '' : String(v));
  }
  put(el, kids);
  return el;
}
function put(el, kids) {
  for (const c of kids.flat(Infinity)) {
    if (c == null || c === false) continue;
    el.append(c instanceof Node ? c : String(c));
  }
  return el;
}
function fill(el, ...kids) {
  el.replaceChildren();
  return put(el, kids);
}
function svg(tag, attrs) {
  const el = document.createElementNS(SVGNS, tag);
  for (const k of Object.keys(attrs || {})) el.setAttribute(k, attrs[k]);
  return el;
}
const ICONS = {
  plus: 'M12 5v14M5 12h14', minus: 'M5 12h14', x: 'M6.5 6.5l11 11M17.5 6.5l-11 11',
  undo: 'M9 6L4 11l5 5M4 11h10a5 5 0 0 1 0 10h-3', redo: 'M15 6l5 5-5 5M20 11H10a5 5 0 0 0 0 10h3',
  fit: 'M4 9V4h5M15 4h5v5M20 15v5h-5M9 20H4v-5',
  left: 'M15 6l-6 6 6 6', right: 'M9 6l6 6-6 6', up: 'M6 15l6-6 6 6', down: 'M6 9l6 6 6-6',
  search: 'M10.5 4a6.5 6.5 0 1 0 0 13a6.5 6.5 0 1 0 0-13zM20 20l-4.8-4.8',
  trim: 'M5 5v14M19 5v14M9 12h6',
  spaces: 'M3 12h5M5.5 9.5L8 12l-2.5 2.5M21 12h-5M18.5 9.5L16 12l2.5 2.5',
  replace: 'M4 8h12M13 5l3 3-3 3M20 16H8M11 13l-3 3 3 3',
  prefix: 'M15 5v14M4 12h7M8 9l3 3-3 3',
  suffix: 'M9 5v14M13 12h7M17 9l3 3-3 3',
  script: 'M5 7l4 4-4 4M11 17h8',
  filter: 'M5 7h14M5 12h14M5 17h8',
  bolt: 'M13 3L5 13.5h6L10 21l8-10.5h-6z',
  paste: 'M9 4h6v3H9zM8 5.5H6V20h12V5.5h-2',
  mic: 'M12 3.5a3 3 0 0 1 3 3V12a3 3 0 0 1-6 0V6.5a3 3 0 0 1 3-3zM6 11.5a6 6 0 0 0 12 0M12 17.5v3',
  copy: 'M9 9h10v10H9zM5 15V5h10',
  warn: 'M12 4l9 16H3zM12 10v4M12 17v.01',
  check: 'M5 12.5l4.5 4.5L19 7.5',
  lib: 'M4 5h16v14H4zM9.5 5v14',
  panel: 'M4 5h16v14H4zM14.5 5v14',
  arrow: 'M5 12h13M13 7l5 5-5 5',
  trash: 'M5 7h14M10 7V5h4v2M7 7l1 12h8l1-12',
  reload: 'M19 8a7.5 7.5 0 1 0 1 6M19.5 3.5V8H15',
};
function icon(name, size = 16) {
  const el = svg('svg', { class: 'ic', viewBox: '0 0 24 24', width: size, height: size, 'aria-hidden': 'true' });
  el.append(svg('path', { d: ICONS[name] || ICONS.warn }));
  return el;
}
const clamp = (v, a, b) => Math.min(b, Math.max(a, v));
const keyOf = v => JSON.stringify(v);
const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`;
const visible = t => t.replace(/\r?\n/g, '⏎').replace(/\t/g, '⇥');
function quote(text, emptyText) {
  return text ? h('q', { text: visible(text) }) : h('q', { class: 'empty', text: emptyText });
}
const inField = t => t instanceof Element && !!t.closest('input,textarea,select,[contenteditable]');

/* ───────────── the step vocabulary ───────────── */
const T = {
  luna: { title: 'Luna · OpenAI', glyph: '☾', desc: 'Edits while you dictate',
    says: 'Uses OpenAI on recorded speech text. Change its settings in GRUVE’s native pipeline timeline. No requests are sent from this studio.' },
  trim: { title: 'Trim', icon: 'trim', desc: 'Remove spaces and line breaks at both ends',
    says: 'Removes spaces and line breaks from both ends of the text.' },
  spaces: { title: 'Collapse spaces', icon: 'spaces', desc: 'One space between words, none at the ends',
    says: 'Joins words with single spaces and removes whitespace at both ends, including line breaks.' },
  replace: { title: 'Replace', icon: 'replace', desc: 'Swap every exact match for other text',
    says: 'Replaces every exact match of the find text. Capitals and spaces must match.' },
  prefix: { title: 'Add prefix', icon: 'prefix', desc: 'Put fixed text before the transcript',
    says: 'Puts the text below in front of whatever reaches this step.' },
  suffix: { title: 'Add suffix', icon: 'suffix', desc: 'Put fixed text after the transcript',
    says: 'Appends the text below to whatever reaches this step.' },
  upper: { title: 'Uppercase', glyph: 'AB', desc: 'Make every letter a capital', says: 'Turns every letter into a capital.' },
  lower: { title: 'Lowercase', glyph: 'ab', desc: 'Make every letter small', says: 'Turns every letter into lowercase.' },
};
const T_ORDER = ['trim', 'spaces', 'replace', 'prefix', 'suffix', 'upper', 'lower'];
const PARAMS = { replace: ['find', 'replace'], prefix: ['text'], suffix: ['text'] };

function clean(s) {
  if (!s || typeof s !== 'object') return { type: 'unknown' };
  switch (s.type) {
    case 'file': case 'preset': return { type: s.type, name: String(s.name ?? '') };
    case 'replace': return { type: 'replace', find: String(s.find ?? ''), replace: String(s.replace ?? '') };
    case 'prefix': case 'suffix': return { type: s.type, text: String(s.text ?? '') };
    case 'trim': case 'spaces': case 'upper': case 'lower': return { type: s.type };
    default: return { ...s };
  }
}
function newStage(type) {
  return clean({ type });
}

/* ───────────── state ───────────── */
const S = {
  doc: null,           // last document from the server
  base: [],            // stages as saved on disk (for the change count and review)
  items: [],           // [{id, s}] the working chain
  sel: null,           // null | 'src' | 'dst' | 'ghost' | item id
  undo: [], redo: [], lastKey: null, lastAt: 0,
  cam: { x: 0, y: 0, z: 1, auto: true },
  L: null, els: new Map(), fresh: null,
  sample: DEFAULT_SAMPLE,
  drag: null, dragEndedAt: 0, pop: null, sheet: null, saving: false, remote: null, banner: null, dead: false,
};
let seq = 0;
const nid = () => 's' + (++seq);

const current = () => S.items.map(i => clean(i.s));
const dirty = () => keyOf(current()) !== keyOf(S.base);
const indexOf = id => S.items.findIndex(i => i.id === id);
const itemOf = id => S.items.find(i => i.id === id) || null;
const fileInfo = name => S.doc.files.find(f => f.name === name);
const presetInfo = name => S.doc.presets.find(p => p.name === name);
function isAction(s) {
  if (s.type === 'file') { const f = fileInfo(s.name); return f ? f.action : s.name.endsWith('.action'); }
  if (s.type === 'preset') { const p = presetInfo(s.name); return !!(p && p.action); }
  return false;
}
const actionIndex = () => S.items.findIndex(i => isAction(i.s));

function describe(s) {
  const t = T[s.type];
  if (t) return { kc: 'transform', title: t.title, icon: t.icon, glyph: t.glyph, code: false, action: false };
  if (s.type === 'file' || s.type === 'preset') {
    const action = isAction(s);
    return { kc: action ? 'action' : s.type, title: s.name, icon: action ? 'bolt' : s.type === 'file' ? 'script' : 'filter',
      code: true, action, noun: s.type === 'file' ? 'script' : 'filter' };
  }
  return { kc: 'unknown', title: 'Unknown step', icon: 'warn', code: false, action: false };
}
function kindEl(d, cls = '') {
  const el = h('span', { class: `kind k-${d.kc} ${cls}`, 'aria-hidden': 'true' });
  if (d.glyph) el.textContent = d.glyph; else el.append(icon(d.icon, 13));
  return el;
}
function metaOf(s) {
  switch (s.type) {
    case 'luna': return summary(s);
    case 'trim': return 'Both ends';
    case 'spaces': return 'Single spaces, trimmed';
    case 'upper': case 'lower': return 'Every letter';
    case 'replace':
      if (!s.find) return ['Find ', quote('', 'nothing yet')];
      return s.replace ? [quote(s.find), ' with ', quote(s.replace)] : ['Delete ', quote(s.find)];
    case 'prefix': return ['Before ', quote(s.text, 'no text yet')];
    case 'suffix': return ['After ', quote(s.text, 'no text yet')];
    case 'file': return isAction(s) ? 'Endpoint script, delivers the text' : 'Local script';
    case 'preset': return isAction(s) ? 'Filter that ends in an endpoint' : 'Runs that filter’s steps';
    default: return `Type “${String(s.type)}” is not known to this studio`;
  }
}
function summary(s) {
  switch (s.type) {
    case 'luna': return [s.mode === 'apply' ? 'Apply edits' : 'Preview only', s.repairs ? 'Commands and spelling' : 'Commands', s.context ? '60 s context' : 'One recording'].join(' · ');
    case 'replace': return s.find ? (s.replace ? `“${visible(s.find)}” with “${visible(s.replace)}”` : `delete “${visible(s.find)}”`) : 'nothing to find';
    case 'prefix': case 'suffix': return s.text ? `“${visible(s.text)}”` : 'no text';
    case 'file': return isAction(s) ? 'endpoint script' : 'script';
    case 'preset': return isAction(s) ? 'filter with endpoint' : 'filter';
    default: return '';
  }
}

/* Run the built-in steps on the sample phrase. Scripts and other filters are never run here.
   Like the delivery pipeline, stop at the first step that leaves no text. */
function simulate() {
  const out = [];
  let t = S.sample, known = true, by = null, blank = false;
  for (const it of S.items) {
    const s = it.s;
    if (blank || !known) { out.push({ known: false, by, skipped: blank }); continue; }
    const before = t;
    switch (s.type) {
      case 'trim': t = t.trim(); break;
      case 'spaces': t = t.split(/\s+/).filter(Boolean).join(' '); break;
      case 'upper': t = t.toUpperCase(); break;
      case 'lower': t = t.toLowerCase(); break;
      case 'replace': if (s.find) t = t.split(s.find).join(s.replace); break;
      case 'prefix': t = s.text + t; break;
      case 'suffix': t = t + s.text; break;
      default: known = false; by = it; out.push({ known: false, by: it, self: true, before }); continue;
    }
    blank = !t.trim();
    out.push({ known: true, before, text: t, blank });
  }
  return { out, final: blank ? (actionIndex() < 0 ? S.sample : null) : known ? t : null, by };
}

function issuesOf() {
  const list = [], n = S.items.length;
  let actions = 0;
  const add = (lvl, it, i, text, detail) => list.push({ lvl, id: it && it.id, i, text, detail });
  S.items.forEach((it, i) => {
    const s = it.s, d = describe(s);
    if (s.type === 'luna' && i !== 0) add('e', it, i, 'Luna must run first', 'Move Luna to the start of the timeline.');
    if (s.type === 'luna' && actionIndex() >= 0) add('e', it, i, 'Luna requires text delivery', 'Remove the final action or Luna.');
    for (const f of PARAMS[s.type] || []) {
      if (s[f].length > MAXSTR) add('e', it, i, `${d.title}: text is too long`, 'Keep it under 16,384 characters.');
      if (s[f].includes('\0')) add('e', it, i, `${d.title}: text contains a null character`, 'Remove it before saving.');
    }
    if (s.type === 'replace' && !s.find) add('e', it, i, 'Replace has nothing to find', 'Type the exact text to look for.');
    if ((s.type === 'prefix' || s.type === 'suffix') && !s.text) add('w', it, i, `${d.title} adds nothing yet`, 'Type the text to add, or remove the step.');
    if (s.type === 'file' && !s.name) add('e', it, i, 'This script step has no script', 'Pick a script.');
    else if (s.type === 'file' && !fileInfo(s.name)) add('w', it, i, `Script ${s.name} was not found`, 'It is not in the library anymore, so saving may fail.');
    if (s.type === 'preset') {
      if (s.name === S.doc.name) add('e', it, i, 'A filter cannot run itself', 'Remove this step or pick another filter.');
      else if (!presetInfo(s.name)) add('w', it, i, `Filter ${s.name} was not found`, 'It is not in the library anymore, so saving may fail.');
    }
    if (d.kc === 'unknown') add('e', it, i, 'This step type is not supported', 'Remove it before saving.');
    if (d.action) { actions++; if (i !== n - 1) add('e', it, i, `${s.name} must be the last step`, 'An endpoint delivers the text, so nothing can run after it.'); }
  });
  if (actions > 1) add('e', null, -1, 'Only one endpoint can deliver the text', 'Remove all but one endpoint.');
  if (n > MAXSTEPS) add('e', null, -1, 'Too many steps', `A filter can run at most ${MAXSTEPS} steps.`);
  return list;
}

/* What changed between two stage lists: keep, add, del, edit (same kind, new settings) and move. */
function diffStages(a, b) {
  const A = a.map(keyOf), B = b.map(keyOf), m = A.length, n = B.length;
  const L = Array.from({ length: m + 1 }, () => new Uint16Array(n + 1));
  for (let i = m - 1; i >= 0; i--) for (let j = n - 1; j >= 0; j--)
    L[i][j] = A[i] === B[j] ? L[i + 1][j + 1] + 1 : Math.max(L[i + 1][j], L[i][j + 1]);
  const ops = [];
  let i = 0, j = 0;
  while (i < m || j < n) {
    if (i < m && j < n && A[i] === B[j]) { ops.push({ op: 'keep', s: b[j] }); i++; j++; }
    else if (j < n && (i >= m || L[i][j + 1] >= L[i + 1][j])) { ops.push({ op: 'add', s: b[j] }); j++; }
    else { ops.push({ op: 'del', s: a[i] }); i++; }
  }
  const dels = ops.filter(o => o.op === 'del');
  for (const o of ops) if (o.op === 'add') {
    const d = dels.find(x => !x.used && keyOf(x.s) === keyOf(o.s));
    if (d) { d.used = true; o.op = 'move'; }
  }
  let run = [];
  const flush = () => {
    for (const o of run) if (o.op === 'add') {
      const d = run.find(x => x.op === 'del' && !x.used && x.s.type === o.s.type);
      if (d) { d.used = true; o.op = 'edit'; o.from = d.s; }
    }
    run = [];
  };
  for (const o of ops) { if (o.op === 'keep') flush(); else run.push(o); }
  flush();
  return ops.filter(o => !(o.op === 'del' && o.used));
}
const changeCount = () => diffStages(S.base, current()).filter(o => o.op !== 'keep').length;

/* ───────────── server ───────────── */
class ApiError extends Error { constructor(status, message) { super(message); this.status = status; } }
async function api(method, path, body) {
  const init = { method, keepalive: path === '/api/chat/stop', headers: { 'X-Studio-Token': TOKEN }, cache: 'no-store', credentials: 'omit', redirect: 'error' };
  if (body !== undefined) { init.headers['Content-Type'] = 'application/json'; init.body = JSON.stringify(body); }
  let res;
  try { res = await fetch(path, init); }
  catch { throw new ApiError(0, 'Filter Studio is not responding. The menu session may have ended.'); }
  let data = null;
  try { data = await res.json(); } catch { /* not JSON */ }
  if (!res.ok) throw new ApiError(res.status, data && typeof data.error === 'string' ? data.error : `The request failed (HTTP ${res.status}).`);
  return data;
}
function normalizeDoc(d) {
  if (!d || typeof d !== 'object' || !Array.isArray(d.stages)) throw new ApiError(0, 'Filter Studio sent a reply this page does not understand.');
  const named = v => (Array.isArray(v) ? v : []).filter(x => x && typeof x.name === 'string').map(x => ({ name: x.name, action: !!x.action, script: !!x.script }));
  return { name: String(d.name ?? ''), active: !!d.active, input: String(d.input ?? ''), revision: String(d.revision ?? ''),
    stages: d.stages.map(clean), files: named(d.files), presets: named(d.presets) };
}
/* Keep item identities where the stage is unchanged, so selection and positions survive a save or reload. */
function itemsFrom(stages) {
  const pool = S.items.slice();
  return stages.map(s => {
    const k = keyOf(s), at = pool.findIndex(p => keyOf(clean(p.s)) === k);
    if (at >= 0) return { id: pool.splice(at, 1)[0].id, s: clean(s) };
    return { id: nid(), s: clean(s) };
  });
}

/* ───────────── edits and history ───────────── */
const snapshot = () => ({ items: S.items.map(i => ({ id: i.id, s: clean(i.s) })), sel: S.sel });
function mutate(fn, coalesce) {
  const now = Date.now();
  if (!(coalesce && S.lastKey === coalesce && now - S.lastAt < 1500)) {
    S.undo.push(snapshot());
    if (S.undo.length > 300) S.undo.shift();
    S.redo = [];
  }
  S.lastKey = coalesce || null;
  S.lastAt = now;
  fn();
}
function travel(from, to, verb) {
  if (!from.length || S.sheet) return;
  to.push(snapshot());
  const snap = from.pop();
  S.items = snap.items;
  S.sel = snap.sel;
  S.lastKey = null;
  renderAll();
  announce(verb);
}
const undo = () => travel(S.undo, S.redo, 'Undone');
const redo = () => travel(S.redo, S.undo, 'Redone');

function defaultSlot() {
  const i = indexOf(S.sel);
  if (i >= 0) return i + 1;
  if (S.sel === 'src') return 0;
  return S.items.length;
}
function addStage(stage, slot) {
  const s = clean(stage), d = describe(s), it = { id: nid(), s };
  const ai = actionIndex();
  let replaced = null;
  mutate(() => {
    if (d.action) {
      if (ai >= 0) { replaced = S.items[ai].s.name; S.items.splice(ai, 1, it); }
      else S.items.push(it);
    } else {
      let i = slot ?? defaultSlot();
      if (ai >= 0) i = Math.min(i, ai);
      S.items.splice(clamp(i, 0, S.items.length), 0, it);
    }
    S.sel = it.id;
  });
  S.fresh = it.id;
  renderAll();
  ensureVisible(it.id);
  const n = indexOf(it.id) + 1;
  if (replaced) toast(`Replaced endpoint ${replaced} with ${s.name}`, { undo: true });
  else announce(`Added ${d.title} as step ${n}`);
  if (PARAMS[s.type]) { openDrawer('insp', true); focusField(); }
}
function removeStage(id) {
  const i = indexOf(id);
  if (i < 0) return;
  const d = describe(S.items[i].s);
  mutate(() => {
    S.items.splice(i, 1);
    const next = S.items[i] || S.items[i - 1];
    S.sel = next ? next.id : null;
  });
  renderAll();
  toast(`Removed ${d.title}`, { undo: true });
}
function duplicateStage(id) {
  const i = indexOf(id);
  if (i < 0 || describe(S.items[i].s).action) return;
  const it = { id: nid(), s: clean(S.items[i].s) };
  mutate(() => { S.items.splice(i + 1, 0, it); S.sel = it.id; });
  S.fresh = it.id;
  renderAll();
  ensureVisible(it.id);
  announce(`Duplicated as step ${i + 2}`);
}
function moveTo(id, slot) {
  const i = indexOf(id);
  if (i < 0) return;
  const d = describe(S.items[i].s);
  if (d.action) { toast('The endpoint always runs last'); return; }
  let t = slot > i ? slot - 1 : slot;
  if (t === i) return;
  mutate(() => {
    const [x] = S.items.splice(i, 1);
    const ai = actionIndex();
    if (ai >= 0) t = Math.min(t, ai);
    S.items.splice(clamp(t, 0, S.items.length), 0, x);
    S.sel = x.id;
  });
  renderAll();
  ensureVisible(id);
  announce(`Moved ${d.title} to step ${indexOf(id) + 1}`);
}
function moveBy(id, delta) {
  const i = indexOf(id);
  if (i < 0) return;
  if (describe(S.items[i].s).action) { toast('The endpoint always runs last'); return; }
  if (delta < 0 && i === 0) return;
  if (delta > 0) {
    const next = S.items[i + 1];
    if (!next) return;
    if (describe(next.s).action) { toast('The endpoint always runs last'); return; }
  }
  moveTo(id, delta < 0 ? i - 1 : i + 2);
}
function setParam(id, field, value) {
  const it = itemOf(id);
  if (!it || it.s[field] === value) return;
  mutate(() => { itemOf(id).s[field] = value; }, `p:${id}:${field}`);
  renderCanvas();
  renderChrome();
  liveStage();
}
function setStage(id, next) {
  if (!itemOf(id)) return;
  mutate(() => { itemOf(id).s = clean(next); });
  renderAll();
}
function replaceAll(stages, sel, message) {
  mutate(() => { S.items = itemsFrom(stages); S.sel = sel; });
  renderAll();
  if (message) toast(message, { undo: true });
}

/* ───────────── layout ───────────── */
const CW = 236, CH = 118, GX = 72, GY = 96, CAPH = 34;
function capWidth(label, mono) { return clamp(Math.round(54 + label.length * 6.4 + mono.length * 7.2), 128, 250); }
function layout() {
  const vw = canvas.clientWidth || 800;
  const vertical = vw < 600;
  const pad = vertical ? 32 : 64;
  const ai = actionIndex();
  const seqNodes = [{ key: 'src', kind: 'src', w: 124, h: CAPH }];
  S.items.forEach((it, i) => seqNodes.push({ key: it.id, kind: 'stage', it, i, w: CW, h: CH }));
  const input = S.doc.input || 'input method';
  if (ai >= 0) seqNodes.push({ key: 'ghost', kind: 'ghost', w: capWidth('No paste', input), h: CAPH });
  else seqNodes.push({ key: 'dst', kind: 'dst', w: capWidth('Paste with', input), h: CAPH });
  let rows = 1;
  if (vertical) {
    const cx = pad + CW / 2;
    let y = pad;
    for (const n of seqNodes) { n.x = Math.round(cx - n.w / 2); n.y = y; n.row = 0; y += n.h + 64; }
  } else {
    const avail = Math.max(vw - pad * 2, CW);
    let x = pad, row = 0;
    for (const n of seqNodes) {
      if (x > pad && x + n.w > pad + avail) { row++; x = pad; }
      n.row = row; n.x = x; n.y = pad + row * (CH + GY) + (CH - n.h) / 2;
      x += n.w + GX;
    }
    rows = row + 1;
  }
  const wires = [];
  for (let k = 0; k < seqNodes.length - 1; k++) {
    const a = seqNodes[k], b = seqNodes[k + 1];
    if (b.kind === 'ghost') continue;
    const w = { k, a, b, io: a.kind === 'src' || b.kind === 'dst', action: b.kind === 'stage' && describe(b.it.s).action };
    if (vertical) {
      const x = a.x + a.w / 2, y1 = a.y + a.h, y2 = b.y;
      w.d = `M${x} ${y1}V${y2 - 7}`; w.head = `M${x} ${y2}l-4.5 -8h9z`; w.mid = [x, (y1 + y2) / 2];
    } else if (a.row === b.row) {
      const y = a.y + a.h / 2, x1 = a.x + a.w, x2 = b.x;
      w.d = `M${x1} ${y}H${x2 - 7}`; w.head = `M${x2} ${y}l-8 -4.5v9z`; w.mid = [(x1 + x2) / 2, y];
    } else {
      const x1 = a.x + a.w, y1 = a.y + a.h / 2, x2 = b.x, y2 = b.y + b.h / 2;
      const gy = pad + a.row * (CH + GY) + CH + GY / 2, xr = x1 + GX / 2, xl = x2 - GX / 2 + 8;
      w.d = roundPath([[x1, y1], [xr, y1], [xr, gy], [xl, gy], [xl, y2], [x2 - 7, y2]], 14);
      w.head = `M${x2} ${y2}l-8 -4.5v9z`; w.mid = [(xr + xl) / 2, gy];
    }
    wires.push(w);
  }
  let bypass = null;
  if (ai < 0 && S.items.length) {
    const src = seqNodes[0], dst = seqNodes[seqNodes.length - 1];
    const sy = src.y + src.h / 2;
    if (vertical) {
      const xg = pad - 18, dy = dst.y + dst.h / 2;
      bypass = { d: roundPath([[src.x, sy], [xg, sy], [xg, dy], [dst.x - 7, dy]], 12), head: `M${dst.x} ${dy}l-8 -4.5v9z` };
    } else {
      const yb = pad + rows * (CH + GY) - GY + 40, xg = pad - 48, dx = dst.x + dst.w / 2;
      bypass = { d: roundPath([[src.x, sy], [xg, sy], [xg, yb], [dx, yb], [dx, dst.y + dst.h + 7]], 14),
        head: `M${dx} ${dst.y + dst.h}l-4.5 8h9z`, label: [(xg + dx) / 2, yb] };
    }
  }
  let w = 0, hgt = 0;
  for (const n of seqNodes) { w = Math.max(w, n.x + n.w); hgt = Math.max(hgt, n.y + n.h); }
  if (bypass && !vertical) hgt = Math.max(hgt, bypass.label[1] + 14);
  let empty = null;
  if (!S.items.length) {
    const wire = wires[0];
    empty = vertical ? [pad + CW / 2, hgt + 28] : [Math.max(wire.mid[0], pad + 170), hgt + 34];
    w = Math.max(w, empty[0] + 170);
    hgt = empty[1] + 150;
  }
  return { nodes: seqNodes, wires, bypass, empty, vertical, pad, w: w + pad, h: hgt + pad };
}
function roundPath(p, r) {
  let d = `M${p[0][0]} ${p[0][1]}`;
  for (let i = 1; i < p.length - 1; i++) {
    const [x0, y0] = p[i - 1], [x, y] = p[i], [x1, y1] = p[i + 1];
    const rr = Math.min(r, Math.hypot(x - x0, y - y0) / 2, Math.hypot(x1 - x, y1 - y) / 2);
    d += `L${x - Math.sign(x - x0) * rr} ${y - Math.sign(y - y0) * rr}Q${x} ${y} ${x + Math.sign(x1 - x) * rr} ${y + Math.sign(y1 - y) * rr}`;
  }
  const l = p[p.length - 1];
  return d + `L${l[0]} ${l[1]}`;
}
/* Insertion slot k puts a step before stage k, on the wire between sequence nodes k and k+1. */
function insertLimit() { const ai = actionIndex(); return ai >= 0 ? ai : S.items.length; }

/* ───────────── canvas rendering ───────────── */
const canvas = $('canvas'), world = $('world'), wiresEl = $('wires'), nodesEl = $('nodes'), overEl = $('overlays');

function renderCanvas() {
  if (!S.doc) return;
  if (S.sel && S.sel !== 'src' && S.sel !== 'dst' && S.sel !== 'ghost' && !itemOf(S.sel)) S.sel = null;
  if (S.sel === 'dst' && actionIndex() >= 0) S.sel = 'ghost';
  if (S.sel === 'ghost' && actionIndex() < 0) S.sel = 'dst';
  const L = S.L = layout();
  const sim = simulate();
  const issues = issuesOf();
  const seen = new Set();
  for (const n of L.nodes) {
    seen.add(n.key);
    let el = S.els.get(n.key);
    const created = !el;
    if (created) {
      el = h('div');
      el.dataset.key = n.key;
      el.addEventListener('pointerdown', onNodeDown);
      el.addEventListener('click', onNodeClick);
      el.addEventListener('dblclick', onNodeDbl);
      S.els.set(n.key, el);
      nodesEl.append(el);
    }
    if (n.kind === 'stage') fillCard(el, n, sim.out[n.i], issues.filter(x => x.id === n.it.id), L.vertical);
    else fillCap(el, n, L.vertical);
    el.style.transform = `translate(${n.x}px,${n.y}px)`;
    el.style.width = n.w + 'px';
    el.style.height = n.h + 'px';
    if (created && S.fresh === n.key) {
      el.classList.add('fresh');
      el.addEventListener('animationend', () => el.classList.remove('fresh'), { once: true });
    }
  }
  S.fresh = null;
  for (const [k, el] of S.els) if (!seen.has(k)) { el.remove(); S.els.delete(k); }
  renderWires(L);
  renderOverlays(L);
  if (S.cam.auto) center(L);
  applyCamera();
}
const blankSays = () => actionIndex() < 0 ? 'No text left: raw transcript is pasted' : 'No text left: nothing is delivered';
function fillCard(el, n, out, issues, vertical) {
  const it = n.it, s = it.s, d = describe(s);
  el.className = `node t-${d.kc === 'action' ? s.type : d.kc}${d.action ? ' action' : ''}${S.sel === it.id ? ' sel' : ''}${S.drag && S.drag.id === it.id ? ' lifted' : ''}`;
  el.setAttribute('role', 'button');
  el.setAttribute('aria-label', `Step ${n.i + 1}: ${d.title}${d.action ? ', endpoint' : ''}`);
  el.setAttribute('aria-current', S.sel === it.id ? 'true' : 'false');
  const worst = issues.some(x => x.lvl === 'e') ? 'e' : issues.length ? 'w' : '';
  const head = h('div', { class: 'nhead' },
    h('span', { class: 'nnum', text: String(n.i + 1) }), kindEl(d),
    h('span', { class: 'nid', text: d.title, title: d.title }),
    d.action ? h('span', { class: 'tagE', text: 'Endpoint' }) : null,
    worst ? h('span', { class: `flag ${worst}`, text: '!', title: issues[0].text }) : null);
  let foot;
  if (out && out.skipped) foot = h('div', { class: 'nout opaque' }, h('span', { text: 'Not run: no text left' }));
  else if (out && out.blank) foot = h('div', { class: 'nout', title: blankSays() }, icon('arrow', 13), h('span', { text: blankSays() }));
  else if (d.action) foot = h('div', { class: 'nout ends' }, icon('bolt', 13), h('span', { text: 'Takes over delivery' }));
  else if (out && out.known) foot = h('div', { class: 'nout', title: out.text }, icon('arrow', 13), h('span', { text: out.text ? `“${visible(out.text)}”` : 'empty text' }));
  else if (out && out.self) foot = h('div', { class: 'nout opaque' }, icon('script', 13), h('span', { text: 'Output comes from the script' }));
  else foot = h('div', { class: 'nout opaque' }, h('span', { text: `Preview pauses at ${out ? describe(out.by.s).title : 'a script'}` }));
  const remove = h('button', { class: 'nx', type: 'button', tabindex: '-1', 'aria-label': `Remove ${d.title}`, title: 'Remove (Delete)' }, icon('x', 12));
  remove.addEventListener('pointerdown', e => e.stopPropagation());
  remove.addEventListener('click', e => { e.stopPropagation(); removeStage(it.id); });
  fill(el, head, h('div', { class: 'nmeta' }, metaOf(s)), foot,
    h('span', { class: `port ${vertical ? 't' : 'l'}` }), d.action ? null : h('span', { class: `port ${vertical ? 'b' : 'r'}` }), remove);
}
function fillCap(el, n, vertical) {
  const input = S.doc.input || 'input method';
  const sel = S.sel === n.key ? ' sel' : '';
  el.setAttribute('role', 'button');
  if (n.kind === 'src') {
    el.className = 'cap src' + sel;
    el.setAttribute('aria-label', 'Transcript: where the text enters');
    el.replaceChildren(icon('mic', 14), h('span', { text: 'Transcript' }), h('i', { class: `port io ${vertical ? 'b' : 'r'}` }));
  } else if (n.kind === 'dst') {
    el.className = 'cap dst' + sel;
    el.setAttribute('aria-label', `Pasted with ${input}`);
    el.title = 'The final text is put on screen by this input method';
    el.replaceChildren(icon('paste', 14), h('span', { text: 'Paste with' }), h('small', { text: input }), h('i', { class: `port io ${vertical ? 't' : 'l'}` }));
  } else {
    el.className = 'cap ghost' + sel;
    el.setAttribute('aria-label', `No paste: the endpoint delivers instead of ${input}`);
    el.title = 'The endpoint delivers the text, so the input method is skipped';
    el.replaceChildren(h('span', { text: 'No paste' }), h('small', { text: input }));
  }
}
function renderWires(L) {
  const frag = document.createDocumentFragment();
  const target = S.drag && S.drag.wire;
  for (const w of L.wires) {
    const hot = S.sel && (S.sel === w.a.key || S.sel === w.b.key);
    const g = svg('g', { class: `w${w.io ? ' io' : ''}${w.action ? ' io into-action' : ''}${hot ? ' hot' : ''}${target === w.k ? ' target' : ''}` });
    g.append(svg('path', { class: 'halo', d: w.d }), svg('path', { class: 'line', d: w.d }), svg('path', { class: 'head', d: w.head }));
    frag.append(g);
  }
  if (L.bypass) {
    const g = svg('g', { class: 'w bypass' });
    g.append(svg('path', { class: 'halo', d: L.bypass.d }), svg('path', { class: 'line', d: L.bypass.d }), svg('path', { class: 'head', d: L.bypass.head }));
    frag.prepend(g);
  }
  wiresEl.replaceChildren(frag);
}
function renderOverlays(L) {
  const kids = [];
  const lim = insertLimit();
  const target = S.drag && S.drag.wire;
  for (const w of L.wires) {
    if (w.k > lim) continue;
    const big = !S.items.length;
    const b = h('button', { class: `ins${big ? ' big' : ''}${target === w.k ? ' target' : ''}`, type: 'button',
      'aria-label': `Add a step ${w.k === 0 ? 'first' : `after step ${w.k}`}`, title: 'Add a step here', 'aria-haspopup': 'dialog', 'aria-expanded': 'false' }, icon('plus', big ? 18 : 13));
    b.style.left = w.mid[0] + 'px';
    b.style.top = w.mid[1] + 'px';
    b.dataset.slot = String(w.k);
    b.addEventListener('click', e => { e.stopPropagation(); openAdd(w.k, b); });
    kids.push(b);
  }
  if (L.bypass && L.bypass.label) {
    const l = h('div', { class: 'bylabel', text: 'Raw transcript if a script fails' });
    l.style.left = L.bypass.label[0] + 'px';
    l.style.top = L.bypass.label[1] + 'px';
    kids.push(l);
  }
  if (L.empty) {
    const quick = h('div', { class: 'quick' });
    const picks = [{ stage: newStage('trim') }, { stage: newStage('spaces') }, { stage: newStage('replace') },
      ...S.doc.files.filter(f => !f.action).slice(0, 2).map(f => ({ stage: { type: 'file', name: f.name } }))];
    for (const p of picks) {
      const d = describe(p.stage);
      quick.append(h('button', { type: 'button', onclick: () => addStage(p.stage, 0) }, kindEl(d), d.title));
    }
    const card = h('div', { class: 'emptycard' },
      h('h2', { text: 'No steps yet' }),
      h('p', { text: `The transcript is pasted exactly as it was heard. Add a step from the library, drop one on the wire, or press A.` }),
      quick);
    card.style.left = L.empty[0] + 'px';
    card.style.top = L.empty[1] + 'px';
    kids.push(card);
  }
  overEl.replaceChildren(...kids);
}

/* ───────────── camera ───────────── */
function applyCamera() {
  const { x, y, z } = S.cam;
  world.style.transform = `translate(${x}px,${y}px) scale(${z})`;
  canvas.style.setProperty('--gx', x + 'px');
  canvas.style.setProperty('--gy', y + 'px');
  canvas.style.setProperty('--gs', 24 * z + 'px');
  const out = $('zoomval');
  if (out) out.textContent = Math.round(z * 100) + '%';
}
function center(L) {
  const vw = canvas.clientWidth, vh = canvas.clientHeight, z = S.cam.z;
  S.cam.x = L.w * z < vw ? Math.round((vw - L.w * z) / 2) : 0;
  S.cam.y = L.h * z < vh ? Math.round((vh - L.h * z) / 2) : 0;
}
function fit() {
  const L = S.L;
  if (!L) return;
  S.cam.z = clamp(Math.min(canvas.clientWidth / L.w, canvas.clientHeight / L.h), 0.35, 1);
  S.cam.auto = true;
  glide();
  center(L);
  applyCamera();
}
function zoomAt(z, px = canvas.clientWidth / 2, py = canvas.clientHeight / 2) {
  const old = S.cam.z;
  z = clamp(z, 0.3, 2);
  if (z === old) return;
  S.cam.x = px - (px - S.cam.x) * z / old;
  S.cam.y = py - (py - S.cam.y) * z / old;
  S.cam.z = z;
  S.cam.auto = false;
  applyCamera();
}
function glide() {
  if (matchMedia('(prefers-reduced-motion: reduce)').matches) return;
  world.style.transition = 'transform .25s cubic-bezier(.2,.8,.2,1)';
  clearTimeout(glide.t);
  glide.t = setTimeout(() => { world.style.transition = ''; }, 280);
}
function ensureVisible(key) {
  const n = S.L && S.L.nodes.find(x => x.key === key);
  if (!n) return;
  const { x, y, z } = S.cam, vw = canvas.clientWidth, vh = canvas.clientHeight, m = 40;
  const l = x + n.x * z, t = y + n.y * z, r = l + n.w * z, b = t + n.h * z;
  if (l >= m && t >= m && r <= vw - m && b <= vh - m) return;
  S.cam.x = Math.round(vw / 2 - (n.x + n.w / 2) * z);
  S.cam.y = Math.round(vh / 2 - (n.y + n.h / 2) * z);
  S.cam.auto = false;
  glide();
  applyCamera();
}

/* ───────────── canvas input ───────────── */
function select(key, opts = {}) {
  S.sel = key;
  renderCanvas();
  renderInspector();
  if (key) ensureVisible(key);
  if (opts.open) openDrawer('insp', true);
  if (key && key !== 'src' && key !== 'dst' && key !== 'ghost') {
    const i = indexOf(key);
    if (i >= 0) announce(`Step ${i + 1} of ${S.items.length}: ${describe(S.items[i].s).title}`);
  } else if (key === 'src') announce('Transcript');
  else if (key) announce('Delivery');
}
function onNodeClick(e) {
  if (Date.now() - S.dragEndedAt < 250) return;
  select(e.currentTarget.dataset.key);
}
function onNodeDbl(e) {
  select(e.currentTarget.dataset.key, { open: true });
  focusField();
}
function onNodeDown(e) {
  const key = e.currentTarget.dataset.key;
  const it = itemOf(key);
  if (!it || e.button !== 0) return;
  e.stopPropagation();
  pressDrag(e, { kind: 'move', id: key, d: describe(it.s) });
}
canvas.addEventListener('pointerdown', e => {
  if (e.button !== 0 && e.button !== 1) return;
  if (e.target instanceof Element && e.target.closest('.node,.cap,.ins,.hud,.banner,.emptycard')) return;
  closePop();
  const start = { x: e.clientX, y: e.clientY, cx: S.cam.x, cy: S.cam.y };
  let moved = false;
  canvas.setPointerCapture(e.pointerId);
  const move = ev => {
    const dx = ev.clientX - start.x, dy = ev.clientY - start.y;
    if (!moved && Math.hypot(dx, dy) < 4) return;
    if (!moved) { moved = true; canvas.dataset.pan = ''; }
    S.cam.x = start.cx + dx;
    S.cam.y = start.cy + dy;
    S.cam.auto = false;
    applyCamera();
  };
  const up = () => {
    canvas.removeEventListener('pointermove', move);
    canvas.removeEventListener('pointerup', up);
    canvas.removeEventListener('pointercancel', up);
    delete canvas.dataset.pan;
    if (!moved && S.sel) select(null);
  };
  canvas.addEventListener('pointermove', move);
  canvas.addEventListener('pointerup', up);
  canvas.addEventListener('pointercancel', up);
});
canvas.addEventListener('wheel', e => {
  if (e.target instanceof Element && e.target.closest('.hud')) return;
  e.preventDefault();
  const r = canvas.getBoundingClientRect();
  if (e.ctrlKey || e.metaKey) zoomAt(S.cam.z * Math.exp(-e.deltaY * (e.deltaMode ? 0.05 : 0.0016)), e.clientX - r.left, e.clientY - r.top);
  else {
    const k = e.deltaMode ? 16 : 1;
    S.cam.x -= (e.shiftKey ? e.deltaY : e.deltaX) * k;
    S.cam.y -= (e.shiftKey ? 0 : e.deltaY) * k;
    S.cam.auto = false;
    applyCamera();
  }
}, { passive: false });

/* ───────────── dragging steps from the library or within the chain ───────────── */
function pressDrag(e, payload) {
  const start = { x: e.clientX, y: e.clientY };
  let active = false;
  const move = ev => {
    if (!active) {
      if (Math.hypot(ev.clientX - start.x, ev.clientY - start.y) < 5) return;
      active = true;
      beginDrag(payload);
    }
    updateDrag(ev);
  };
  const finish = commit => ev => {
    window.removeEventListener('pointermove', move);
    window.removeEventListener('pointerup', onUp);
    window.removeEventListener('pointercancel', onCancel);
    window.removeEventListener('keydown', onKey, true);
    if (active) endDrag(commit && ev);
  };
  const onUp = finish(true), onCancel = finish(false);
  const onKey = ev => { if (ev.key === 'Escape') { ev.preventDefault(); ev.stopPropagation(); onCancel(); } };
  window.addEventListener('pointermove', move);
  window.addEventListener('pointerup', onUp);
  window.addEventListener('pointercancel', onCancel);
  window.addEventListener('keydown', onKey, true);
}
function beginDrag(p) {
  closePop();
  S.drag = { ...p, slot: null, wire: null };
  canvas.dataset.drag = '';
  const ghost = h('div', { class: 'ghostdrag no' }, kindEl(p.d), h('span', { text: p.d.title }), h('small'));
  $('layer').append(ghost);
  S.drag.ghost = ghost;
  if (p.kind === 'move') { const el = S.els.get(p.id); if (el) el.classList.add('lifted'); }
}
function updateDrag(ev) {
  const g = S.drag;
  g.ghost.style.transform = `translate(${ev.clientX + 14}px,${ev.clientY + 12}px)`;
  const hit = findSlot(ev);
  g.slot = hit ? hit.slot : null;
  const wire = hit ? hit.wire : null;
  g.ghost.classList.toggle('no', !hit);
  g.ghost.lastChild.textContent = hit ? hit.note : g.kind === 'move' && g.d.action ? 'The endpoint always runs last' : 'Drop on a wire';
  if (wire !== g.wire) {
    g.wire = wire;
    renderWires(S.L);
    for (const b of overEl.querySelectorAll('.ins')) b.classList.toggle('target', Number(b.dataset.slot) === wire);
  }
}
function findSlot(ev) {
  const r = canvas.getBoundingClientRect();
  if (ev.clientX < r.left || ev.clientX > r.right || ev.clientY < r.top || ev.clientY > r.bottom) return null;
  const g = S.drag, L = S.L;
  const wx = (ev.clientX - r.left - S.cam.x) / S.cam.z, wy = (ev.clientY - r.top - S.cam.y) / S.cam.z;
  const n = S.items.length, ai = actionIndex();
  if (g.kind === 'new' && g.d.action) {
    const wire = ai >= 0 ? ai : n;
    return { slot: wire, wire, note: ai >= 0 ? `Replace endpoint ${S.items[ai].s.name}` : 'Becomes the endpoint' };
  }
  if (g.kind === 'move' && g.d.action) return null;
  const from = g.kind === 'move' ? indexOf(g.id) : -1;
  let best = null, bd = Infinity;
  for (const w of L.wires) {
    const k = w.k;
    if (k > (ai >= 0 ? ai : n)) continue;
    if (from >= 0 && (k === from || k === from + 1)) continue;
    const dd = Math.hypot(w.mid[0] - wx, w.mid[1] - wy);
    if (dd < bd) { bd = dd; best = k; }
  }
  if (best == null || bd > 320) return null;
  const pos = from >= 0 && best > from ? best : best + 1;
  return { slot: best, wire: best, note: `Insert as step ${pos}` };
}
function endDrag(ev) {
  const g = S.drag;
  S.drag = null;
  S.dragEndedAt = Date.now();
  g.ghost.remove();
  delete canvas.dataset.drag;
  if (ev && g.slot != null) {
    if (g.kind === 'new') { addStage(g.stage, g.slot); openDrawer('lib', false); return; }
    moveTo(g.id, g.slot);
    if (S.els.get(g.id)) S.els.get(g.id).classList.remove('lifted');
    return;
  }
  renderCanvas();
}

/* ───────────── library ───────────── */
function entries() {
  const d = S.doc;
  return [
    ...T_ORDER.map(t => ({ key: 't:' + t, group: 'builtin', stage: newStage(t), d: describe(newStage(t)), desc: T[t].desc })),
    ...d.files.map(f => { const s = { type: 'file', name: f.name }; return { key: 'f:' + f.name, group: 'files', stage: s, d: describe(s),
      desc: f.action ? 'Endpoint: delivers the text itself' : 'Local script' }; }),
    ...d.presets.filter(p => p.name !== d.name).map(p => { const s = { type: 'preset', name: p.name }; return { key: 'p:' + p.name, group: 'presets', stage: s, d: describe(s),
      desc: p.action ? 'Filter that ends in an endpoint' : 'Runs that filter’s steps' }; }),
  ];
}
const GROUPS = [
  { id: 'builtin', title: 'Built-in', hint: 'Previewed live', none: '' },
  { id: 'files', title: 'Scripts', hint: 'Run on this computer', none: 'No local scripts found.' },
  { id: 'presets', title: 'Other filters', hint: 'Linked by name', none: 'No other filters to include.' },
];
const matches = (e, q) => !q || `${e.d.title} ${e.desc}`.toLowerCase().includes(q);
function renderLibrary() {
  const body = $('libbody');
  const focusKey = document.activeElement && body.contains(document.activeElement) ? document.activeElement.dataset.key : null;
  const q = $('libsearch').value.trim().toLowerCase();
  const all = entries();
  const used = new Set(S.items.map(i => i.s.type + ':' + (i.s.name ?? '')));
  const kids = [];
  let shown = 0;
  for (const g of GROUPS) {
    const list = all.filter(e => e.group === g.id), vis = list.filter(e => matches(e, q));
    shown += vis.length;
    if (q && !vis.length) continue;
    const sec = h('section', { class: 'lsec' }, h('h3', {}, g.title, h('small', { text: String(list.length) }), h('span', { text: g.hint })));
    if (!list.length) sec.append(h('p', { class: 'none', text: g.none }));
    for (const e of vis) {
      const inUse = (e.stage.type === 'file' || e.stage.type === 'preset') && used.has(e.stage.type + ':' + e.stage.name);
      const b = h('button', { class: `litem${e.d.code ? ' code' : ''}${inUse ? ' used' : ''}`, type: 'button',
        'aria-label': `Add ${e.d.title}${e.d.action ? ', endpoint' : ''}`, title: e.d.action ? 'Becomes the last step and delivers the text' : 'Click to add, or drag onto a wire' },
        kindEl(e.d),
        h('span', {}, h('b', {}, h('span', { text: e.d.title }), e.d.action ? h('span', { class: 'tagE', text: 'Endpoint' }) : null),
          h('small', { text: inUse ? 'Already in this chain' : e.desc })),
        h('span', { class: 'plus', 'aria-hidden': 'true' }, icon('plus', 13)));
      b.dataset.key = e.key;
      b.addEventListener('pointerdown', ev => { if (ev.button === 0) pressDrag(ev, { kind: 'new', stage: e.stage, d: e.d }); });
      b.addEventListener('click', () => {
        if (Date.now() - S.dragEndedAt < 250) return;
        addStage(e.stage);
        openDrawer('lib', false);
      });
      sec.append(b);
    }
    kids.push(sec);
  }
  if (q && !shown) kids.push(h('section', { class: 'lsec' }, h('p', { class: 'none', text: `Nothing matches “${q}”.` })));
  body.replaceChildren(...kids);
  if (focusKey) { const el = body.querySelector(`[data-key="${CSS.escape(focusKey)}"]`); if (el) el.focus({ preventScroll: true }); }
}

/* ───────────── add menu (on a wire, or the A key) ───────────── */
function openAdd(slot, anchor) {
  closePop();
  const all = entries();
  let q = '', idx = 0, shown = [];
  const input = h('input', { class: 'in', type: 'search', placeholder: 'Find a step', 'aria-label': 'Find a step', autocomplete: 'off', spellcheck: 'false' });
  const list = h('div', { class: 'scroll', role: 'listbox', 'aria-label': 'Steps' });
  const pop = h('div', { class: 'pop', role: 'dialog', 'aria-label': 'Add a step' }, input, list);
  const choose = e => { closePop(); addStage(e.stage, slot); };
  function draw() {
    shown = all.filter(e => matches(e, q));
    idx = clamp(idx, 0, Math.max(0, shown.length - 1));
    const kids = [];
    for (const g of GROUPS) {
      const vis = shown.filter(e => e.group === g.id);
      if (!vis.length) continue;
      kids.push(h('h4', { text: g.title }));
      for (const e of vis) {
        const n = shown.indexOf(e);
        const b = h('button', { class: `mi${e.d.code ? ' code' : ''}${n === idx ? ' on' : ''}`, type: 'button', role: 'option', 'aria-selected': n === idx ? 'true' : 'false', tabindex: '-1' },
          kindEl(e.d), h('span', { text: e.d.title }), e.d.action ? h('small', { text: 'Endpoint' }) : null);
        b.addEventListener('click', () => choose(e));
        b.addEventListener('pointermove', () => { if (idx !== n) { idx = n; draw(); } });
        kids.push(b);
      }
    }
    if (!shown.length) kids.push(h('div', { class: 'empty', text: `Nothing matches “${q}”.` }));
    list.replaceChildren(...kids);
    const on = list.querySelector('.on');
    if (on) on.scrollIntoView({ block: 'nearest' });
  }
  input.addEventListener('input', () => { q = input.value.trim().toLowerCase(); idx = 0; draw(); });
  pop.addEventListener('keydown', e => {
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { e.preventDefault(); idx = clamp(idx + (e.key === 'ArrowDown' ? 1 : -1), 0, shown.length - 1); draw(); }
    else if (e.key === 'Enter') { e.preventDefault(); if (shown[idx]) choose(shown[idx]); }
    else if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); closePop(); canvas.focus({ preventScroll: true }); }
    else if (e.key === 'Tab') { e.preventDefault(); input.focus(); }
  });
  draw();
  $('layer').append(pop);
  const r = anchor ? anchor.getBoundingClientRect() : canvas.getBoundingClientRect();
  const ph = pop.offsetHeight, pw = pop.offsetWidth;
  const ax = anchor ? r.left + r.width / 2 : r.left + r.width / 2, ay = anchor ? r.bottom : r.top + r.height / 2 - ph / 2;
  let top = anchor ? ay + 8 : ay;
  if (top + ph > innerHeight - 8) top = anchor ? r.top - 8 - ph : innerHeight - 8 - ph;
  pop.style.left = clamp(ax - pw / 2, 8, innerWidth - pw - 8) + 'px';
  pop.style.top = clamp(top, 8, innerHeight - ph - 8) + 'px';
  if (anchor) anchor.setAttribute('aria-expanded', 'true');
  const outside = ev => { if (!pop.contains(ev.target) && !(anchor && anchor.contains(ev.target))) closePop(); };
  document.addEventListener('pointerdown', outside, true);
  S.pop = { el: pop, close: () => { document.removeEventListener('pointerdown', outside, true); pop.remove(); if (anchor) anchor.setAttribute('aria-expanded', 'false'); } };
  input.focus();
}
function closePop() { if (S.pop) { S.pop.close(); S.pop = null; } }
function openAddDefault() {
  const slot = Math.min(defaultSlot(), insertLimit());
  const anchor = overEl.querySelector(`.ins[data-slot="${slot}"]`);
  if (anchor) {
    const n = S.L.wires.find(w => w.k === slot);
    if (n) ensureVisibleAt(n.mid);
  }
  openAdd(slot, anchor);
}
function ensureVisibleAt([x, y]) {
  const { z } = S.cam, vw = canvas.clientWidth, vh = canvas.clientHeight;
  const sx = S.cam.x + x * z, sy = S.cam.y + y * z;
  if (sx > 40 && sx < vw - 40 && sy > 40 && sy < vh - 40) return;
  S.cam.x = Math.round(vw / 2 - x * z);
  S.cam.y = Math.round(vh / 2 - y * z);
  S.cam.auto = false;
  applyCamera();
}

/* ───────────── inspector ───────────── */
const ibody = $('ibody');
let live = null; // refs into the stage inspector that update while typing
function top(text) {
  return h('div', { class: 'itop' }, h('span', { text }), h('span', { class: 'sp' }),
    h('button', { class: 'iconbtn close', type: 'button', 'aria-label': 'Close details', onclick: () => openDrawer('insp', false) }, icon('x', 14)));
}
function sec(title, note, ...kids) { return h('section', { class: 'sec' }, h('h3', {}, title, note ? h('small', { text: note }) : null), kids); }
function code(t) { return h('code', { text: t }); }
function renderInspector() {
  if (!S.doc) return;
  live = null;
  let kids;
  if (S.sel === 'src') kids = transcriptPanel();
  else if (S.sel === 'dst' || S.sel === 'ghost') kids = deliveryPanel();
  else if (S.sel && itemOf(S.sel)) kids = stagePanel(itemOf(S.sel));
  else kids = overviewPanel();
  fill(ibody, kids);
  liveStage();
}
function deliverySays() {
  const ai = actionIndex(), input = S.doc.input || 'the input method';
  if (ai >= 0) return h('p', { class: 'says flow' }, h('b', { text: S.items[ai].s.name }), ' ends the chain and delivers the text itself. Nothing is pasted, and if any step fails nothing is delivered.');
  return h('p', { class: 'says flow' }, 'The result is pasted with ', code(input), '.',
    S.items.length ? ' If a step fails or leaves no text, the raw transcript is pasted instead.' : '');
}
function overviewPanel() {
  const d = S.doc, n = S.items.length, issues = issuesOf();
  const story = h('ol', { class: 'story' });
  story.append(h('li', { class: 'io' }, storyBtn('src', h('span', { class: 'n' }, icon('mic', 11)), 'Transcript', 'What the engine heard')));
  S.items.forEach((it, i) => {
    const ds = describe(it.s), bad = issues.find(x => x.id === it.id);
    story.append(h('li', { class: ds.code ? 'code' : '' }, storyBtn(it.id, h('span', { class: 'n', text: String(i + 1) }), ds.title, summary(it.s) || T[it.s.type]?.desc || '',
      bad ? h('span', { class: `flag ${bad.lvl}`, text: '!' }) : null)));
  });
  const ai = actionIndex();
  if (ai < 0) story.append(h('li', { class: 'io out' }, storyBtn('dst', h('span', { class: 'n' }, icon('paste', 11)), 'Paste', `with ${d.input || 'the input method'}`)));
  else story.append(h('li', { class: 'io act' }, storyBtn('ghost', h('span', { class: 'n' }, icon('x', 10)), 'No paste', 'The endpoint delivers')));
  const acts = h('div', { class: 'pacts' },
    h('button', { class: 'btn small', type: 'button', onclick: openAddDefault }, icon('plus', 14), 'Add a step'),
    n ? h('button', { class: 'btn small ghost', type: 'button', onclick: () => replaceAll([], null, 'Removed all steps') }, 'Remove all steps') : null,
    dirty() ? h('button', { class: 'btn small ghost', type: 'button', onclick: () => replaceAll(S.base, null, 'Discarded unsaved changes') }, 'Discard changes') : null);
  return [
    top('Filter'),
    h('div', { class: 'ititle' }, h('h2', { class: 'code', text: d.name })),
    h('p', { class: 'says' }, d.active
      ? [h('b', { text: 'Active.' }), ' Your next dictation runs through this filter once it is saved.']
      : [h('b', { text: 'Not active.' }), ' Saving does not change dictation until you pick this filter in the dictation menu.']),
    deliverySays(),
    acts,
    sec('Order', plural(n, 'step', 'steps'), story),
    issues.length ? sec('Needs attention', null, issueList(issues)) : null,
    sec('Keyboard', null, keysList()),
  ];
}
function storyBtn(key, badge, title, sub, extra) {
  return h('button', { type: 'button', 'aria-current': S.sel === key ? 'true' : 'false', onclick: () => select(key) },
    badge, h('span', {}, h('b', { text: title }), sub ? h('small', { text: sub }) : null), extra || h('span'));
}
function issueList(issues) {
  return h('div', { class: 'issues' }, issues.map(x => {
    const b = h(x.id ? 'button' : 'div', { class: `issue ${x.lvl}`, type: x.id ? 'button' : null },
      h('span', { class: `flag ${x.lvl}`, text: '!' }), h('span', {}, x.text, h('small', { text: x.detail })));
    if (x.id) b.addEventListener('click', () => { select(x.id); focusField(); });
    return b;
  }));
}
function keysList() {
  const rows = [['Add a step', ['A']], ['Select previous / next', ['←', '→']], ['Move step earlier / later', ['Alt', '←', '→']],
    ['Remove step', ['Delete']], ['Duplicate step', ['Ctrl', 'D']], ['Undo / redo', ['Ctrl', 'Z', 'Ctrl', 'Shift', 'Z']],
    ['Review and save', ['Ctrl', 'S']], ['Zoom / fit', ['+', '−', '0']]];
  return h('dl', { class: 'keys' }, rows.map(([t, ks]) => h('div', {}, h('dt', { text: t }), h('dd', {}, ks.map(k => h('kbd', { text: k }))))));
}
function transcriptPanel() {
  const ta = h('textarea', { class: 'ta mono', rows: 3, maxLength: 2000, spellcheck: 'false', 'aria-label': 'Sample phrase' });
  ta.value = S.sample;
  ta.addEventListener('input', () => {
    S.sample = ta.value;
    renderCanvas();
    showResult();
  });
  const result = h('div');
  const showResult = () => {
    const { final } = simulate();
    fill(result, final != null && S.items.length ? h('div', { class: 'sec' }, h('div', { class: 'pv' }, h('span', { text: 'Result' }), pvText(final, true))) : null);
  };
  showResult();
  return [
    top('Start'),
    h('div', { class: 'ititle' }, h('span', { class: 'kind k-action' }, icon('mic', 15)), h('h2', { text: 'Transcript' })),
    h('p', { class: 'says' }, 'The text the speech engine heard, before any step runs. Every step receives the output of the step before it.'),
    h('label', { class: 'fld' }, h('span', {}, 'Sample phrase', h('small', { text: 'Only used for previews' })), ta,
      h('p', { text: 'Built-in steps show their result on each card. Scripts and linked filters are never run by the studio, so the preview pauses at the first one.' })),
    result,
  ];
}
function deliveryPanel() {
  const ai = actionIndex(), input = S.doc.input || 'the input method';
  if (ai >= 0) {
    const name = S.items[ai].s.name;
    return [top('End'),
      h('div', { class: 'ititle' }, h('h2', { text: 'No paste' })),
      h('p', { class: 'says flow' }, h('b', { text: name }), ' is this chain’s endpoint. It receives the final text and handles delivery itself, so ', code(input), ' is skipped.'),
      h('p', { class: 'says' }, 'If any step fails, the endpoint does not run and nothing is pasted, so an editing command never turns into typed text.'),
      h('div', { class: 'pacts' }, h('button', { class: 'btn small', type: 'button', onclick: () => select(S.items[ai].id) }, icon('bolt', 14), `Open ${name}`))];
  }
  return [top('End'),
    h('div', { class: 'ititle' }, h('span', { class: 'kind k-preset' }, icon('paste', 14)), h('h2', { text: 'Paste' })),
    h('p', { class: 'says flow' }, 'The final text goes to the input method ', code(input), ', which puts it on screen.'),
    h('p', { class: 'says' }, 'Input methods are chosen in the dictation menu; this studio only edits the filter. To deliver some other way, add an endpoint script as the last step.'),
    S.items.length ? h('p', { class: 'says w' }, 'If a step fails or leaves no text, the raw transcript is pasted instead and the failure is reported.') : null];
}
function pvText(t, after) {
  return h('code', { class: after ? 'after' : '' }, t === '' ? h('span', { class: 'ws', text: 'empty text' }) : `“${visible(t)}”`);
}
function field(label, note, input, hint) {
  return h(input.tagName === 'DIV' ? 'div' : 'label', { class: 'fld' }, h('span', {}, label, note ? h('small', { text: note }) : null), input, hint ? h('p', { text: hint }) : null);
}
function textInput(it, f, placeholder) {
  const ta = h('textarea', { class: 'ta mono', rows: 2, maxLength: MAXSTR, spellcheck: 'false', placeholder });
  ta.value = it.s[f];
  ta.dataset.field = f;
  ta.addEventListener('input', () => setParam(it.id, f, ta.value));
  return ta;
}
function segOf(it, pairs) {
  const box = h('div', { class: 'seg', role: 'group' });
  for (const [type, label] of pairs) {
    const b = h('button', { type: 'button', 'aria-pressed': it.s.type === type ? 'true' : 'false', text: label });
    b.dataset.type = type;
    b.addEventListener('click', () => {
      if (it.s.type === type) return;
      setStage(it.id, { ...it.s, type });
      const again = ibody.querySelector(`.seg [data-type="${type}"]`);
      if (again) again.focus();
    });
    box.append(b);
  }
  return box;
}
function refSelect(it, kind) {
  const i = indexOf(it.id), last = i === S.items.length - 1;
  const others = S.items.some(x => x.id !== it.id && isAction(x.s));
  const list = kind === 'file' ? S.doc.files : S.doc.presets.filter(p => p.name !== S.doc.name);
  const sel = h('select', { class: 'sl' });
  if (!list.some(x => x.name === it.s.name)) sel.append(h('option', { value: it.s.name, text: `${it.s.name || '(none)'} (not found)`, selected: true }));
  for (const x of list) {
    const blocked = x.action && (!last || others);
    sel.append(h('option', { value: x.name, text: x.action ? `${x.name}  (endpoint)` : x.name, disabled: blocked, selected: x.name === it.s.name }));
  }
  sel.addEventListener('change', () => setStage(it.id, { type: kind, name: sel.value }));
  return sel;
}
function stagePanel(it) {
  const i = indexOf(it.id), n = S.items.length, s = it.s, d = describe(s);
  const kids = [top(`Step ${i + 1} of ${n}`), h('div', { class: 'ititle' }, kindEl(d), h('h2', { class: d.code ? 'code' : '', text: d.title }))];
  if (T[s.type]) kids.push(h('p', { class: 'says' }, T[s.type].says));
  if (s.type === 'trim' || s.type === 'spaces') kids.push(field('Kind', null, segOf(it, [['trim', 'Trim ends'], ['spaces', 'Collapse spaces']])));
  if (s.type === 'upper' || s.type === 'lower') kids.push(field('Case', null, segOf(it, [['upper', 'Uppercase'], ['lower', 'Lowercase']])));
  if (s.type === 'replace') {
    kids.push(field('Find', 'exact text', textInput(it, 'find', 'Text to look for')),
      field('Replace with', 'empty deletes', textInput(it, 'replace', 'Leave empty to delete each match')));
  }
  if (s.type === 'prefix' || s.type === 'suffix') {
    kids.push(field('Position', null, segOf(it, [['prefix', 'Before the text'], ['suffix', 'After the text']])),
      field('Text', 'spaces count', textInput(it, 'text', s.type === 'prefix' ? 'For example: Note: ' : 'For example: .')));
  }
  if (s.type === 'file') {
    kids.push(h('p', { class: `says${d.action ? ' flow' : ''}` }, d.action
      ? ['Runs the local script ', code(s.name), ' with the text on standard input. As the endpoint it delivers the result itself, so nothing is pasted. If it fails, nothing is delivered.']
      : ['Runs the local script ', code(s.name), ' with the text on standard input and passes its output on. If it fails or prints nothing, the raw transcript is pasted.']),
    field('Script', null, refSelect(it, 'file'), 'Scripts are referenced by name and run by GRUVE, never by this page.'));
  }
  if (s.type === 'preset') {
    kids.push(h('p', { class: `says${d.action ? ' flow' : ''}` }, 'Runs every step of the filter ', code(s.name), ' here, as it is saved on disk. Edits to that filter apply to this one too.',
      d.action ? ' It ends in an endpoint, so it has to be the last step.' : ''),
    field('Filter', null, refSelect(it, 'preset')));
  }
  const info = s.type === 'file' ? fileInfo(s.name) : s.type === 'preset' ? presetInfo(s.name) : null;
  if (info?.script) kids.push(h('button', { class: 'btn', onclick: () => python.open(s) }, 'Edit Python Node'));
  if (describe(s).kc === 'unknown') kids.push(h('p', { class: 'says e' }, 'This step type is not supported here. Remove it before saving.'));
  const pv = h('div', { class: 'pv' });
  const iss = h('div');
  kids.push(h('section', { class: 'sec' }, h('h3', {}, 'Preview', h('small', { text: 'on the sample phrase' })), pv), iss);
  const first = i === 0, lastStep = i === n - 1, nextAction = S.items[i + 1] && describe(S.items[i + 1].s).action;
  kids.push(h('div', { class: 'pacts' },
    h('button', { class: 'btn small', type: 'button', disabled: first || d.action, title: 'Alt+←', onclick: () => moveBy(it.id, -1) }, icon('left', 14), 'Earlier'),
    h('button', { class: 'btn small', type: 'button', disabled: lastStep || d.action || nextAction, title: 'Alt+→', onclick: () => moveBy(it.id, 1) }, 'Later', icon('right', 14)),
    d.action ? null : h('button', { class: 'btn small', type: 'button', title: 'Ctrl+D', onclick: () => duplicateStage(it.id) }, icon('copy', 14), 'Duplicate'),
    h('button', { class: 'btn small danger', type: 'button', title: 'Delete', onclick: () => removeStage(it.id) }, icon('trash', 14), 'Remove')));
  if (d.action) kids.push(h('p', { class: 'hint', style: 'margin-top:8px' }, 'The endpoint always stays last. Add other steps before it.'));
  live = { id: it.id, pv, iss };
  return kids;
}
function liveStage() {
  if (!live) return;
  const i = indexOf(live.id);
  if (i < 0) return;
  const it = S.items[i], o = simulate().out[i], d = describe(it.s);
  const rows = [];
  if (o.skipped) rows.push(h('span', { text: 'In' }), h('span', { class: 'op', text: 'Not run: an earlier step leaves no text' }));
  else if (o.blank) rows.push(h('span', { text: 'In' }), pvText(o.before), h('span', { text: 'Out' }), h('span', { class: 'op', text: blankSays() }));
  else if (o.known) rows.push(h('span', { text: 'In' }), pvText(o.before), h('span', { text: 'Out' }), pvText(o.text, true));
  else if (o.self) rows.push(h('span', { text: 'In' }), pvText(o.before), h('span', { text: 'Out' }),
    h('span', { class: 'op', text: d.action ? 'Delivered by the endpoint' : 'Whatever the script prints' }));
  else rows.push(h('span', { text: 'In' }), h('span', { class: 'op', text: `Output of ${describe(o.by.s).title}, which the studio does not run` }));
  live.pv.replaceChildren(...rows);
  const issues = issuesOf().filter(x => x.id === live.id);
  live.iss.replaceChildren(issues.length ? h('div', { class: 'sec' }, issueList(issues)) : '');
  for (const ta of ibody.querySelectorAll('textarea[data-field]'))
    ta.classList.toggle('bad', (ta.dataset.field === 'find' && !it.s.find) || ta.value.includes('\0'));
}
function focusField() {
  requestAnimationFrame(() => { const f = ibody.querySelector('textarea,select'); if (f) f.focus(); });
}

/* ───────────── top bar ───────────── */
function renderChrome() {
  const d = S.doc;
  $('fname').textContent = d.name;
  const st = $('fstate');
  st.hidden = false;
  st.className = `fstate${d.active ? ' on' : ''}`;
  st.lastChild.textContent = d.active ? 'Active' : 'Not active';
  st.title = d.active ? 'Dictation uses this filter' : 'Pick this filter in the dictation menu to use it';
  $('undo').disabled = !S.undo.length;
  $('redo').disabled = !S.redo.length;
  const count = dirty() ? Math.max(1, changeCount()) : 0;
  const ledger = $('ledger');
  ledger.className = `ledger${count ? ' hot' : ''}`;
  ledger.disabled = !count;
  ledger.replaceChildren(h('i'), count ? plural(count, 'change', 'changes') : 'Saved', count ? h('span', { class: 'long', text: ' not saved' }) : '');
  ledger.title = count ? 'Review changes' : 'Everything is saved';
  $('save').disabled = !count;
  document.title = `${count ? '• ' : ''}${d.name} – Filter Studio`;
}
function renderAll() {
  renderCanvas();
  renderLibrary();
  renderInspector();
  renderChrome();
}

/* ───────────── review, save, conflicts ───────────── */
function opRow(o) {
  const d = describe(o.s);
  const sign = { keep: '', add: '+', del: '−', edit: '~', move: '↕' }[o.op];
  const note = { keep: '', add: 'added', del: 'removed', edit: 'changed', move: 'moved' }[o.op];
  const sub = o.op === 'edit' && keyOf(o.from) !== keyOf(o.s)
    ? (o.from.type === o.s.type ? `${summary(o.from) || describe(o.from).title} → ${summary(o.s) || d.title}` : `${describe(o.from).title} → ${d.title}`)
    : summary(o.s);
  return h('li', { class: o.op }, h('i', { text: sign }),
    h('span', {}, h('b', { class: d.code ? 'code' : '', text: d.title }), sub ? h('small', { text: sub }) : null),
    note ? h('em', { text: note }) : h('em'));
}
function endRow(stages) {
  const a = stages.length && isAction(stages[stages.length - 1]);
  return h('li', { class: 'end' }, h('i', { text: '⏵' }),
    h('span', {}, h('b', { text: a ? `${stages[stages.length - 1].name} delivers` : 'Paste' }), h('small', { text: a ? 'no paste' : `with ${S.doc.input || 'the input method'}` })), h('em'));
}
function diffList(from, to) {
  return h('ul', { class: 'diff' },
    h('li', { class: 'end' }, h('i', { text: '⏵' }), h('span', {}, h('b', { text: 'Transcript' })), h('em')),
    diffStages(from, to).map(opRow), endRow(to));
}
function check(cls, mark, ...text) { return h('div', { class: `check ${cls}` }, h('i', { text: mark }), h('span', {}, text)); }
function openReview() {
  if (!S.doc || S.dead) return;
  if (!dirty()) { toast('Nothing to save'); return; }
  closePop();
  S.sheet = { mode: 'review', error: null, stages: current(), active: S.doc.active, input: S.doc.input };
  renderSheet();
}
function closeSheet() {
  if (S.saving) return;
  S.sheet = null;
  const old = $('scrim');
  if (old) old.remove();
  canvas.focus({ preventScroll: true });
}
function renderSheet() {
  const old = $('scrim');
  if (old) old.remove();
  if (!S.sheet) return;
  const sheet = S.sheet.mode === 'conflict' ? conflictSheet() : reviewSheet();
  const scrim = h('div', { class: 'scrim', id: 'scrim' }, sheet);
  scrim.addEventListener('pointerdown', e => { if (e.target === scrim) closeSheet(); });
  $('layer').prepend(scrim);
  const f = sheet.querySelector('footer .btn.primary:not(:disabled)') || sheet.querySelector('footer .btn');
  if (f) f.focus();
}
function reviewSheet() {
  const now = S.sheet.stages, issues = issuesOf(), errors = issues.filter(x => x.lvl === 'e');
  const wasAct = S.base.length && isAction(S.base[S.base.length - 1]), isAct = now.length && isAction(now[now.length - 1]);
  const input = S.doc.input || 'the input method';
  const checks = h('div', { class: 'checks' });
  if (wasAct !== isAct || (wasAct && isAct && S.base[S.base.length - 1].name !== now[now.length - 1].name))
    checks.append(check('w', '!', 'Delivery changes', h('small', { text: isAct ? `${now[now.length - 1].name} will deliver the text; nothing is pasted.` : `The text will be pasted with ${input} again.` })));
  else checks.append(check('ok', '✓', isAct ? 'Endpoint unchanged' : 'Still pasted', h('small', { text: isAct ? `${now[now.length - 1].name} delivers the text.` : `with ${input}` })));
  checks.append(S.doc.active
    ? check('w', '!', 'This filter is active', h('small', { text: 'Your next dictation uses the saved chain.' }))
    : check('ok', '✓', 'Not active', h('small', { text: 'Saving does not change current dictation.' })));
  if (!now.length) checks.append(check('ok', '✓', 'No steps', h('small', { text: 'The transcript will be pasted as heard.' })));
  for (const x of issues) checks.append(check(x.lvl === 'e' ? 'no' : 'w', '!', x.text, h('small', { text: x.detail })));
  if (!issues.length) checks.append(check('ok', '✓', 'No problems found', h('small', { text: 'Scripts are checked again by GRUVE when saving.' })));
  const saveBtn = h('button', { class: 'btn primary', type: 'button', disabled: S.saving || errors.length > 0, onclick: () => save(S.doc.revision) },
    S.saving ? 'Saving…' : 'Save filter');
  return h('div', { class: 'sheet', role: 'dialog', 'aria-modal': 'true', 'aria-labelledby': 'sheet-title' },
    h('header', {}, h('div', {}, h('h2', { id: 'sheet-title', text: `Save ${S.doc.name}` }),
      h('p', { text: 'Check what changes, then write it to disk.' })),
      h('button', { class: 'iconbtn', type: 'button', 'aria-label': 'Close', onclick: closeSheet }, icon('x', 15))),
    h('div', { class: 'body' }, h('div', { class: 'savegrid' }, diffList(S.base, now), checks)),
    h('footer', {},
      S.sheet.error ? h('span', { class: 'note', role: 'alert', style: 'color:var(--err)', text: `Not saved: ${S.sheet.error}` })
        : errors.length ? h('span', { class: 'note', text: `Fix ${plural(errors.length, 'problem', 'problems')} to save.` }) : h('span', { class: 'note', text: 'Saving writes the filter folder on disk.' }),
      h('span', { class: 'sp' }),
      h('button', { class: 'btn ghost', type: 'button', disabled: S.saving, onclick: closeSheet }, 'Keep editing'),
      saveBtn));
}
function conflictSheet() {
  const remote = S.remote, now = S.sheet.stages, errors = issuesOf().filter(x => x.lvl === 'e');
  return h('div', { class: 'sheet', role: 'dialog', 'aria-modal': 'true', 'aria-labelledby': 'sheet-title' },
    h('header', {}, h('div', {}, h('h2', { id: 'sheet-title', text: 'This filter changed on disk' }),
      h('p', { text: 'It was saved somewhere else after you opened it. Your edits are still here. The list shows how your version differs from the one on disk.' })),
      h('button', { class: 'iconbtn', type: 'button', 'aria-label': 'Close', onclick: closeSheet }, icon('x', 15))),
    h('div', { class: 'body' }, diffList(remote.stages, now)),
    h('footer', {},
      S.sheet.error ? h('span', { class: 'note', role: 'alert', style: 'color:var(--err)', text: `Not saved: ${S.sheet.error}` })
        : h('span', { class: 'note', text: 'Loading the disk version keeps your edits in undo.' }),
      h('span', { class: 'sp' }),
      h('button', { class: 'btn ghost', type: 'button', disabled: S.saving, onclick: closeSheet }, 'Keep editing'),
      h('button', { class: 'btn', type: 'button', disabled: S.saving, onclick: loadRemote }, icon('reload', 14), 'Load disk version'),
      h('button', { class: 'btn primary', type: 'button', disabled: S.saving || errors.length > 0, onclick: () => save(remote.revision) },
        S.saving ? 'Saving…' : 'Save mine over it')));
}
async function save(revision) {
  if (S.saving || !S.sheet) return;
  const { stages } = S.sheet;
  S.saving = true;
  S.sheet.error = null;
  renderSheet();
  try {
    // The sheet says whether saving changes dictation. Show it again if that is no longer true.
    const now = normalizeDoc(await api('GET', '/api/chain'));
    if (S.sheet.mode === 'review' && (now.active !== S.sheet.active || now.input !== S.sheet.input)) {
      takeLists(now);
      Object.assign(S.sheet, { active: now.active, input: now.input });
      S.saving = false;
      S.sheet.error = 'the active filter or input method changed; check again';
      renderSheet();
      renderAll();
      return;
    }
    const doc = normalizeDoc(await api('POST', '/api/chain', { revision, stages }));
    S.saving = false;
    adopt(doc);
    S.remote = null;
    hideBanner();
    closeSheet();
    renderAll();
    toast(`Saved ${doc.name}`);
  } catch (err) {
    S.saving = false;
    if (err.status === 403) { closeSheet(); sessionLost(err.message); return; }
    let fresh = null;
    if (err.status) { try { fresh = normalizeDoc(await api('GET', '/api/chain')); } catch { /* keep the first error */ } }
    if (fresh && (fresh.revision !== revision || /changed since|reload/i.test(err.message))) {
      S.remote = fresh;
      takeLists(fresh);
      S.sheet = { mode: 'conflict', error: fresh.revision === revision ? err.message : null, stages };
    } else {
      if (fresh) takeLists(fresh);
      S.sheet.error = err.message;
    }
    renderSheet();
    renderAll();
  }
}
function adopt(doc, replaceItems) {
  S.doc = doc;
  S.base = doc.stages;
  if (replaceItems !== false) S.items = itemsFrom(doc.stages);
}
function takeLists(fresh) {
  S.doc = { ...S.doc, files: fresh.files, presets: fresh.presets, active: fresh.active, input: fresh.input };
}
function loadRemote() {
  const remote = S.remote;
  if (!remote) return;
  S.doc = remote;
  S.base = remote.stages;
  S.remote = null;
  S.sheet = null;
  const old = $('scrim');
  if (old) old.remove();
  hideBanner();
  replaceAll(remote.stages, null, 'Loaded the disk version');
}
async function refresh() {
  if ($('pythonDialog').open) return;
  if (!S.doc || S.saving || S.dead || S.drag || S.sheet) return;
  let fresh;
  try { fresh = normalizeDoc(await api('GET', '/api/chain')); }
  catch (err) { if (err.status === 403 || err.status === 0) sessionLost(err.message); return; }
  if (S.sheet) return;  // Opened meanwhile; it was drawn from the previous answer.
  applyRefresh(fresh);
}
function applyRefresh(fresh) {
  if (fresh.revision === S.doc.revision) {
    const before = keyOf([S.doc.files, S.doc.presets, S.doc.active, S.doc.input]);
    takeLists(fresh);
    if (keyOf([fresh.files, fresh.presets, fresh.active, fresh.input]) !== before) renderAll();
    return;
  }
  if (!dirty()) {
    S.doc = fresh;
    S.base = fresh.stages;
    S.items = itemsFrom(fresh.stages);
    renderAll();
    toast('Reloaded: this filter changed on disk');
    return;
  }
  S.remote = fresh;
  takeLists(fresh);
  renderAll();
  showBanner('warn', 'This filter changed on disk while you were editing.', [
    h('button', { class: 'btn small', type: 'button', onclick: () => { S.sheet = { mode: 'conflict', error: null, stages: current() }; renderSheet(); } }, 'Compare'),
  ]);
}
function sessionLost(message) {
  if (S.dead) return;
  S.dead = true;
  showBanner('err', `${message || 'This editing session ended.'} Copy anything you need first; reopening loads the filter from disk.`, []);
  $('save').disabled = true;
}

/* ───────────── banner, toasts, status ───────────── */
function showBanner(kind, text, actions) {
  const b = $('banner');
  b.className = `banner${kind === 'err' ? ' err' : ''}`;
  fill(b, icon('warn', 15), h('span', { text }), actions,
    kind === 'err' ? null : h('button', { class: 'iconbtn', type: 'button', 'aria-label': 'Dismiss', onclick: hideBanner }, icon('x', 13)));
  b.hidden = false;
}
function hideBanner() { const b = $('banner'); if (!S.dead) b.hidden = true; }
function toast(text, opts = {}) {
  const t = h('div', { class: `toast${opts.err ? ' err' : ''}` }, icon(opts.err ? 'warn' : 'check', 15), h('span', { text }));
  if (opts.undo) t.append(h('button', { type: 'button', text: 'Undo', onclick: () => { undo(); t.remove(); } }));
  const box = $('toasts');
  box.append(t);
  while (box.children.length > 3) box.firstChild.remove();
  setTimeout(() => t.remove(), opts.undo ? 7000 : 4000);
  announce(text);
}
function announce(text) { const s = $('status'); s.textContent = ''; requestAnimationFrame(() => { s.textContent = text; }); }

/* ───────────── drawers on narrow windows ───────────── */
const stage = $('stage');
const narrow = q => matchMedia(q).matches;
function openDrawer(which, open) {
  const isDrawer = which === 'lib' ? narrow('(max-width:860px)') : narrow('(max-width:1180px)');
  if (!isDrawer && open) return;
  if (open) stage.dataset[which] = ''; else delete stage.dataset[which];
  $(which === 'lib' ? 'libtoggle' : 'insptoggle').setAttribute('aria-expanded', open ? 'true' : 'false');
  if (open && which === 'lib') openDrawer('insp', false);
  if (open && which === 'insp' && narrow('(max-width:860px)')) openDrawer('lib', false);
}

/* ───────────── keyboard ───────────── */
document.addEventListener('keydown', e => {
  if ($('pythonDialog').open) return;
  if (!S.doc) return;
  const mod = e.ctrlKey || e.metaKey, k = e.key;
  if (S.sheet) {
    if (k === 'Escape') { e.preventDefault(); closeSheet(); }
    return;
  }
  if (S.pop || S.drag) return;
  if (mod && k.toLowerCase() === 's') { e.preventDefault(); openReview(); return; }
  if (inField(e.target)) {
    if (k === 'Escape') { e.target.blur(); canvas.focus({ preventScroll: true }); }
    return;
  }
  if (mod && !e.altKey && k.toLowerCase() === 'z') { e.preventDefault(); if (e.shiftKey) redo(); else undo(); return; }
  if (mod && k.toLowerCase() === 'y') { e.preventDefault(); redo(); return; }
  const sel = itemOf(S.sel) ? S.sel : null;
  if (mod && k.toLowerCase() === 'd') { if (sel) { e.preventDefault(); duplicateStage(sel); } return; }
  if (mod || (e.target instanceof Element && e.target.closest('button') && (k === 'Enter' || k === ' '))) return;
  if (!(e.target === document.body || canvas.contains(e.target))) return;
  const order = ['src', ...S.items.map(i => i.id), actionIndex() >= 0 ? 'ghost' : 'dst'];
  const at = order.indexOf(S.sel);
  const back = k === 'ArrowLeft' || k === 'ArrowUp', fwd = k === 'ArrowRight' || k === 'ArrowDown';
  if ((back || fwd) && e.altKey) { if (sel) { e.preventDefault(); moveBy(sel, back ? -1 : 1); } return; }
  if ((k === '[' || k === ']') && sel) { e.preventDefault(); moveBy(sel, k === '[' ? -1 : 1); return; }
  if (back || fwd) {
    e.preventDefault();
    const next = at < 0 ? (fwd ? 0 : order.length - 1) : clamp(at + (fwd ? 1 : -1), 0, order.length - 1);
    select(order[next]);
    canvas.focus({ preventScroll: true });
    return;
  }
  if (k === 'Home' || k === 'End') { e.preventDefault(); select(order[k === 'Home' ? 0 : order.length - 1]); return; }
  if ((k === 'Delete' || k === 'Backspace') && sel) { e.preventDefault(); removeStage(sel); return; }
  if (k === 'a' || k === 'A' || k === 'Insert') { e.preventDefault(); openAddDefault(); return; }
  if (k === 'Enter' && S.sel) { e.preventDefault(); openDrawer('insp', true); focusField(); return; }
  if (k === 'Escape') { if (S.sel) select(null); openDrawer('insp', false); openDrawer('lib', false); return; }
  if (k === '+' || k === '=') { e.preventDefault(); zoomAt(S.cam.z * 1.2); return; }
  if (k === '-' || k === '_') { e.preventDefault(); zoomAt(S.cam.z / 1.2); return; }
  if (k === '0') { e.preventDefault(); fit(); return; }
  if (k === '1') { e.preventDefault(); S.cam.z = 1; S.cam.auto = true; glide(); center(S.L); applyCamera(); }
});

/* ───────────── static chrome ───────────── */
function buildChrome() {
  $('undo').append(icon('undo', 15));
  $('undo').setAttribute('aria-label', 'Undo');
  $('undo').title = 'Undo (Ctrl+Z)';
  $('undo').addEventListener('click', undo);
  $('redo').append(icon('redo', 15));
  $('redo').setAttribute('aria-label', 'Redo');
  $('redo').title = 'Redo (Ctrl+Shift+Z)';
  $('redo').addEventListener('click', redo);
  $('ledger').addEventListener('click', openReview);
  put($('save'), [h('span', { text: 'Review' }), h('span', { class: 'long', text: ' and save' })]);
  $('save').title = 'Review changes, then save (Ctrl+S)';
  $('save').addEventListener('click', openReview);
  $('libtoggle').append(icon('lib', 16));
  $('libtoggle').setAttribute('aria-label', 'Step library');
  $('libtoggle').addEventListener('click', () => openDrawer('lib', !('lib' in stage.dataset)));
  $('insptoggle').append(icon('panel', 16));
  $('insptoggle').setAttribute('aria-label', 'Details');
  $('insptoggle').addEventListener('click', () => openDrawer('insp', !('insp' in stage.dataset)));
  $('libsearch').before(icon('search', 14));
  $('libsearch').addEventListener('input', renderLibrary);
  $('libsearch').addEventListener('keydown', e => {
    if (e.key === 'Enter') { e.preventDefault(); const first = $('libbody').querySelector('.litem'); if (first) first.click(); }
    if (e.key === 'ArrowDown') { e.preventDefault(); const first = $('libbody').querySelector('.litem'); if (first) first.focus(); }
  });
  $('libbody').addEventListener('keydown', e => {
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
    const items = [...$('libbody').querySelectorAll('.litem')], i = items.indexOf(document.activeElement);
    if (i < 0) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.key === 'ArrowUp' && i === 0) $('libsearch').focus();
    else (items[clamp(i + (e.key === 'ArrowDown' ? 1 : -1), 0, items.length - 1)]).focus();
  });
  const line = (dash, color) => { const s = svg('svg', { width: 22, height: 8, 'aria-hidden': 'true' }); s.append(svg('path', { d: 'M1 4H21', stroke: color, 'stroke-width': 1.8, 'stroke-linecap': 'round', 'stroke-dasharray': dash || 'none' })); return s; };
  put($('key'), [
    h('span', {}, line('', 'var(--flow)'), 'Text flows'),
    h('span', {}, h('span', { class: 'kind k-transform', style: 'width:12px;height:12px;border-radius:4px' }), 'Built-in'),
    h('span', {}, h('span', { class: 'kind k-action', style: 'width:12px;height:12px' }), 'Endpoint delivers'),
    h('span', {}, line('1.5 5', 'var(--ink3)'), 'Fallback'),
  ]);
  const zb = (ic, label, fn) => h('button', { type: 'button', 'aria-label': label, title: label, onclick: fn }, icon(ic, 15));
  put($('zoom'), [zb('minus', 'Zoom out (−)', () => zoomAt(S.cam.z / 1.2)),
    h('output', { id: 'zoomval', title: 'Reset to 100% (1)', text: '100%' }),
    zb('plus', 'Zoom in (+)', () => zoomAt(S.cam.z * 1.2)), zb('fit', 'Fit chain (0)', fit)]);
  $('zoomval').addEventListener('click', () => { S.cam.z = 1; S.cam.auto = true; glide(); center(S.L); applyCamera(); });
}

function fatal(title, text) {
  $('boot').replaceChildren(h('div', {}, h('h2', { text: title }), h('p', { text })));
  $('boot').hidden = false;
}

const python = pythonWorkspace({
  api, h, $, addStage, revision: () => S.doc.revision,
  saved(doc, changed) {
    const fresh = normalizeDoc(doc);
    if (changed) return applyRefresh(fresh);
    adopt(fresh, false);
    renderAll();
  },
});
$('python').onclick = () => python.open();

async function boot() {
  buildChrome();
  if (!TOKEN) { fatal('Open this filter from the dictation menu', 'Filter Studio opens from the filter menu, which gives each session a private link. This address has no session in it.'); return; }
  let doc;
  try { doc = normalizeDoc(await api('GET', '/api/chain')); }
  catch (err) { fatal('This filter could not be opened', err.message); return; }
  adopt(doc);
  canvas.classList.add('still');
  renderAll();
  if (S.L && (S.L.h > canvas.clientHeight || S.L.w > canvas.clientWidth)) fit();
  requestAnimationFrame(() => canvas.classList.remove('still'));
  $('boot').hidden = true;
  canvas.focus({ preventScroll: true });
  if (START === 'python') python.open();
  let resizeTimer = 0;
  new ResizeObserver(() => {
    canvas.classList.add('still');
    renderCanvas();
    clearTimeout(resizeTimer);
    resizeTimer = setTimeout(() => canvas.classList.remove('still'), 120);
  }).observe(canvas);
  setInterval(() => {
    if (S.dead) return;
    api('GET', '/api/ping').catch(err => { if (err.status === 403 || err.status === 0) sessionLost(err.message); });
  }, 120000);
  window.addEventListener('focus', refresh);
  document.addEventListener('visibilitychange', () => { if (document.visibilityState === 'visible') refresh(); });
  window.addEventListener('beforeunload', e => { if (dirty() && !S.dead) { e.preventDefault(); e.returnValue = ''; } });
}

boot();
})();
