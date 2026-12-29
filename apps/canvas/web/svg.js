// Writes SVG from the same calls that paint a canvas. The painter draws a shape once, and a picture made of pixels and
// one made of paths cannot drift apart. Only what the painter uses of a canvas is here: a new call has to be added.

const round = value => +value.toFixed(3);
// XML has no place for most control characters, such as the ones a terminal colours its lines with: one of them and no
// reader opens the file.
const UNWRITABLE = /[^\x09\x0A\x0D\x20-\uD7FF\uE000-\uFFFD\u{10000}-\u{10FFFF}]/gu;
export const escape = text => String(text).replace(UNWRITABLE, '').replace(/[&<>"]/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]);

/** `rgba(1,2,3,.5)` or `#rrggbb` as a colour and an opacity, which every reader of SVG understands. */
export function paint(style) {
  const parts = /^rgba?\(([^)]+)\)$/.exec(style)?.[1].split(',').map(Number);
  if (!parts) return [style, 1];
  const [r, g, b, a = 1] = parts;
  return [`#${[r, g, b].map(v => Math.round(v).toString(16).padStart(2, '0')).join('')}`, a];
}

class Fade {
  constructor(line) {
    this.line = line;
    this.stops = [];
  }

  addColorStop(at, style) {
    this.stops.push([at, style]);
  }
}

/** Stands in for the context of a canvas. `elements` are the pieces of SVG so far and `defs` what they refer to. */
export class Vector {
  constructor() {
    this.elements = [];
    this.defs = new Map();
    this.stack = [];
    this.path = '';
    Object.assign(this, {
      matrix: [1, 0, 0], globalAlpha: 1, fillStyle: '#000', strokeStyle: '#000', lineWidth: 1, lineCap: 'butt', lineJoin: 'miter',
      dash: [], font: '10px sans-serif', textAlign: 'start', textBaseline: 'alphabetic', shadowColor: 'transparent', shadowBlur: 0, shadowOffsetY: 0,
      clipped: '',
    });
    /** The pictures that can be drawn, each with the address that holds its bytes. */
    this.pictures = new Map();
  }

  save() {
    const { matrix, globalAlpha, fillStyle, strokeStyle, lineWidth, lineCap, lineJoin, dash, font, textAlign, shadowColor, shadowBlur, shadowOffsetY, clipped } = this;
    this.stack.push({ matrix: [...matrix], globalAlpha, fillStyle, strokeStyle, lineWidth, lineCap, lineJoin, dash, font, textAlign, shadowColor, shadowBlur, shadowOffsetY, clipped });
  }

  restore() {
    Object.assign(this, this.stack.pop());
  }

  // Shapes are only ever moved and scaled evenly, so a scale and an offset are the whole matrix.
  translate(x, y) {
    const [s, tx, ty] = this.matrix;
    this.matrix = [s, tx + x * s, ty + y * s];
  }

  scale(by) {
    this.matrix[0] *= by;
  }

  setLineDash(dash) {
    this.dash = dash;
  }

  createLinearGradient(...line) {
    return new Fade(line);
  }

  beginPath() {
    this.path = '';
  }

  moveTo(x, y) {
    this.path += `M${round(x)} ${round(y)}`;
  }

  lineTo(x, y) {
    this.path += `${this.path ? 'L' : 'M'}${round(x)} ${round(y)}`;
  }

  bezierCurveTo(...at) {
    this.path += `C${at.map(round).join(' ')}`;
  }

  closePath() {
    this.path += 'Z';
  }

  rect(x, y, w, h) {
    this.path += `M${round(x)} ${round(y)}h${round(w)}v${round(h)}h${round(-w)}Z`;
  }

  roundRect(x, y, w, h, r = 0) {
    if (!(r > 0)) return this.rect(x, y, w, h);
    const corner = (dx, dy) => `a${round(r)} ${round(r)} 0 0 1 ${round(dx * r)} ${round(dy * r)}`;
    this.path += `M${round(x + r)} ${round(y)}h${round(w - 2 * r)}${corner(1, 1)}v${round(h - 2 * r)}${corner(-1, 1)}h${round(2 * r - w)}${corner(-1, -1)}v${round(2 * r - h)}${corner(1, -1)}Z`;
  }

  /** Part of a circle, joined to what the path has so far, as a canvas does it. */
  arc(x, y, r, from, to, back = false) {
    const turn = 2 * Math.PI, way = back ? -1 : 1, gone = (to - from) * way;
    const sweep = gone >= turn ? turn : ((gone % turn) + turn) % turn;
    const at = angle => `${round(x + r * Math.cos(angle))} ${round(y + r * Math.sin(angle))}`;
    this.path += `${this.path ? 'L' : 'M'}${at(from)}`;
    // A whole circle ends where it begins, which one arc cannot say.
    const steps = Math.max(1, Math.ceil(sweep / (Math.PI / 2) - 1e-9));
    for (let i = 1; i <= steps; i++) this.path += `A${round(r)} ${round(r)} 0 0 ${back ? 0 : 1} ${at(from + (way * sweep * i) / steps)}`;
  }

  fill(rule) {
    if (!this.path) return;
    this.elements.push(`<path d="${this.path}"${this.filled(this.fillStyle)}${rule === 'evenodd' ? ' fill-rule="evenodd"' : ''}${this.shadow()}${this.placed()}/>`);
  }

  stroke() {
    if (!this.path) return;
    this.elements.push(`<path d="${this.path}" fill="none"${this.stroked()}${this.placed()}/>`);
  }

  /**
   * What is drawn from now on shows only inside the path, until the state before it is restored. The path is kept in the
   * coordinates it was drawn in, which are the ones of every element that is cut by it.
   */
  clip() {
    if (this.path) this.clipped = ` clip-path="url(#${this.named('clip', `><path d="${this.path}"/>`, 'clipPath')})"`;
  }

  /**
   * A picture in a rectangle, stretched to it as a canvas does. Its bytes are in the file, as the address that
   * `pictures` has for it: a picture without one would be a hole that nobody sees until the file is opened elsewhere.
   */
  drawImage(image, x, y, w, h) {
    const address = this.pictures.get(image);
    if (!address) throw new Error('A picture has no bytes to put into the file.');
    this.elements.push(`<image x="${round(x)}" y="${round(y)}" width="${round(w)}" height="${round(h)}" preserveAspectRatio="none" href="${escape(address)}"${this.clipped}${this.placed()}/>`);
  }

  fillText(text, x, y) {
    this.elements.push(`<text x="${round(x)}" y="${round(y)}"${this.lettered()}${this.filled(this.fillStyle)}${this.placed()}>${escape(text)}</text>`);
  }

  strokeText(text, x, y) {
    this.elements.push(`<text x="${round(x)}" y="${round(y)}"${this.lettered()} fill="none"${this.stroked()}${this.placed()}>${escape(text)}</text>`);
  }

  /** A canvas would measure with the real font. This is near enough to know how much room words take. */
  measureText(text) {
    const size = parseFloat(/([\d.]+)px/.exec(this.font)?.[1] ?? 10);
    return { width: [...String(text)].length * size * 0.54 };
  }

  placed() {
    const [s, x, y] = this.matrix;
    const moved = x || y ? `translate(${round(x)} ${round(y)})` : '', scaled = s !== 1 ? `scale(${+s.toPrecision(6)})` : '';
    const alpha = this.globalAlpha < 1 ? ` opacity="${round(this.globalAlpha)}"` : '';
    return `${alpha}${moved || scaled ? ` transform="${[moved, scaled].filter(Boolean).join(' ')}"` : ''}`;
  }

  filled(style) {
    if (style instanceof Fade) {
      const [x1, y1, x2, y2] = style.line.map(round);
      const stops = style.stops.map(([at, each]) => {
        const [tone, alpha] = paint(each);
        return `<stop offset="${round(at)}" stop-color="${tone}"${alpha < 1 ? ` stop-opacity="${round(alpha)}"` : ''}/>`;
      });
      return ` fill="url(#${this.named('fade', `gradientUnits="userSpaceOnUse" x1="${x1}" y1="${y1}" x2="${x2}" y2="${y2}">${stops.join('')}`, 'linearGradient')})"`;
    }
    const [tone, alpha] = paint(style);
    return ` fill="${tone}"${alpha < 1 ? ` fill-opacity="${round(alpha)}"` : ''}`;
  }

  stroked() {
    const [tone, alpha] = paint(this.strokeStyle), { lineCap, lineJoin, dash } = this;
    return ` stroke="${tone}"${alpha < 1 ? ` stroke-opacity="${round(alpha)}"` : ''} stroke-width="${round(this.lineWidth)}"`
      + `${lineCap !== 'butt' ? ` stroke-linecap="${lineCap}"` : ''}${lineJoin !== 'miter' ? ` stroke-linejoin="${lineJoin}"` : ''}`
      + `${dash.length ? ` stroke-dasharray="${dash.map(round).join(' ')}"` : ''}`;
  }

  lettered() {
    const [, weight = '400', size, family] = /^(?:(\d+)\s+)?([\d.]+)px\s+(.+)$/.exec(this.font) || [, , '10', 'sans-serif'];
    const anchor = { center: 'middle', right: 'end', end: 'end' }[this.textAlign];
    return ` font-family="${escape(family)}" font-size="${round(+size)}" font-weight="${weight}"${anchor ? ` text-anchor="${anchor}"` : ''} xml:space="preserve"`;
  }

  /** The shadow of a canvas keeps its size on the screen, the one of a filter grows with its shape. */
  shadow() {
    if (!this.shadowBlur || this.shadowColor === 'transparent') return '';
    const [tone, alpha] = paint(this.shadowColor), [s] = this.matrix;
    const soft = round(this.shadowBlur / 2 / s), down = round(this.shadowOffsetY / s);
    // A filter is cut off at the edge of its box, and the box of a wide and flat shape is flat.
    const made = `x="-100%" y="-300%" width="300%" height="700%"><feDropShadow dx="0" dy="${down}" stdDeviation="${soft}" flood-color="${tone}" flood-opacity="${round(alpha)}"/>`;
    return ` filter="url(#${this.named('lift', made, 'filter')})"`;
  }

  /** One definition for all that are alike. */
  named(kind, inside, tag) {
    const found = this.defs.get(inside);
    if (found) return found.id;
    const id = `${kind}${this.defs.size + 1}`;
    this.defs.set(inside, { id, text: `<${tag} id="${id}" ${inside}</${tag}>` });
    return id;
  }

  /** The drawing as a document. `more` are definitions and `under` elements that go below everything, as text. */
  document({ width, height, more = '', under = '' }) {
    const defs = more + [...this.defs.values()].map(def => def.text).join('');
    return `<svg xmlns="http://www.w3.org/2000/svg" width="${round(width)}" height="${round(height)}" viewBox="0 0 ${round(width)} ${round(height)}">`
      + `${defs ? `<defs>${defs}</defs>` : ''}${under}${this.elements.join('')}</svg>`;
  }
}
