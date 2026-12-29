// Pictures of a surface to keep or to pass on. Everything goes through `render`, which paints a settled scene off the
// screen in the coordinates of its surface. Where the camera of the window is, and what moves there, plays no part.
import { color, css } from './palette.js';
import * as images from './images.js';
import { DRAW } from './painter.js';
import { smooth } from './space.js';
import { Vector, escape } from './svg.js';

/** What the sizes mean, in pixels. All are 16 to 9. */
export const SIZES = { '1080p': [1920, 1080], '2k': [2560, 1440], '4k': [3840, 2160] };
const KINDS = { png: 'image/png', jpeg: 'image/jpeg', webp: 'image/webp', svg: 'image/svg+xml', html: 'text/html' };
const FAMILIES = { body: 'Figtree', hand: 'Patrick Hand' };
const FACES = {
  Figtree: ['fonts/Figtree.ttf', '300 900'],
  Newsreader: ['fonts/Newsreader.ttf', '200 800'],
  'Patrick Hand': ['fonts/PatrickHand.ttf', '400'],
};
const TITLE = 'Newsreader, serif';

// ---------- what a scene covers ----------
let ruler;
/** How wide words are. Without a browser it is a guess, which is enough for a margin. */
function widthOf(text, font) {
  if (ruler === undefined) ruler = globalThis.document?.createElement?.('canvas')?.getContext?.('2d') ?? null;
  if (!ruler?.measureText) return new Vector().measureText.call({ font }, text).width;
  ruler.font = font;
  return ruler.measureText(text).width;
}

/** How far the shadow of something lifted can reach beyond it: as blurred and as far below as the painter draws it. */
const SHADOW = 26 + 9;

/**
 * The box around what a node paints, as [left, top, right, bottom] on its surface, or nothing if it paints nothing. This
 * is not the area that reacts to a pointer: a link is drawn far outside of that one.
 */
export function extent(node, measure = widthOf) {
  let box = null;
  const add = (x, y, by = 0) => {
    box ??= [Infinity, Infinity, -Infinity, -Infinity];
    box[0] = Math.min(box[0], x - by); box[1] = Math.min(box[1], y - by);
    box[2] = Math.max(box[2], x + by); box[3] = Math.max(box[3], y + by);
  };
  for (const shape of node.shapes) {
    if (shape.shape === 'rect' || shape.shape === 'image') {
      const [x, y, w, h] = shape.rect, by = shape.stroke ? shape.width / 2 : 0;
      add(x, y, by);
      add(x + w, y + h, by);
    } else if (shape.shape === 'curve') {
      const by = shape.width / 2 + (shape.heads.some(Boolean) ? 5 + shape.width * 2.6 : 0);
      for (const [x, y] of shape.points) add(x, y, by);
    } else if (shape.shape === 'area') {
      for (const [x, y] of shape.points) { add(x, y); add(x, shape.base); }
    } else if (shape.shape === 'blob') {
      for (const [x, y] of shape.outlines.flat()) add(x, y);
    } else if (shape.shape === 'arc') {
      add(0, 0, shape.outer);
    } else if (shape.shape === 'text') {
      const [x, y] = shape.at, font = `${shape.weight} ${shape.size}px ${FAMILIES[shape.font] ?? FAMILIES.body}, sans-serif`;
      const wide = Math.max(0, ...shape.lines.map(line => measure(line, font))), by = shape.halo ? shape.size * 0.28 : 0;
      const left = shape.align === 'center' ? x - wide / 2 : x;
      add(left, y, by);
      add(left + wide, y + shape.lines.length * shape.size * shape.leading, by);
    }
  }
  return box && [box[0] + node.at[0], box[1] + node.at[1], box[2] + node.at[0], box[3] + node.at[1]];
}

/**
 * Whether a node is asked for. A key can be the key of a node or the name of its thing, which has all its parts. Two of
 * them belong to no thing that can be pointed at, the line and the area of a series in a chart: their key is a space,
 * what they are, and the name (` line sales`). Other keys that begin with a space, such as the labels of an axis, are
 * only their own.
 */
function asked(wanted) {
  return node => wanted.has(node.key) || (node.thing !== undefined && wanted.has(node.thing))
    || [' line ', ' area '].some(part => node.key.startsWith(part) && wanted.has(node.key.slice(part.length)));
}

/** The nodes that are asked for. It is a mistake to ask for things of which none is there. */
function chosen(scene, keys) {
  if (!keys) return scene.nodes;
  const nodes = scene.nodes.filter(asked(new Set(keys)));
  if (!nodes.length) throw new Error('None of the things that were asked for is there.');
  return nodes;
}

/** How large the title is and how far from the corner. In a picture that is too narrow for it, it is smaller. */
function heading(title, unit, padding, width, measure = widthOf) {
  const side = Math.max(padding * 0.55, 20 * unit);
  if (!title) return { letters: 0, side, wide: 0 };
  let letters = 27 * unit, wide = measure(title, `420 ${letters}px ${TITLE}`);
  if (width && wide > width - 2 * side) [letters, wide] = [(letters * Math.max(width - 2 * side, 1)) / wide, Math.max(width - 2 * side, 1)];
  return { letters, side, wide: wide + 2 * side };
}

/** Both sides of a picture that has no shape of its own: a side that is missing follows from the other, 16 to 9. */
const sides = ({ width, height }, [w, h]) => [width ?? (height ? Math.round((height * w) / h) : w), height ?? (width ? Math.round((width * h) / w) : h)];

/**
 * Where everything goes in a picture: its size in pixels, how many pixels a unit of the surface is, and the pixel at
 * which the surface begins. What is shown sits in the middle of the room that the margins leave, so they are the same
 * left and right, and the same above and below.
 *
 * Without a size a unit is a pixel. With one side given, the other follows from what is shown.
 */
export function layout(scene, { keys, crop, width, height, padding, limit, title } = {}, measure) {
  let nodes = chosen(scene, keys);
  let box = crop;
  if (!box) {
    const boxes = nodes.map(node => extent(node, measure)).filter(Boolean);
    // What a module wants in view counts as well, but not when only some of its things are asked for.
    if (!keys && scene.bounds) { const [x, y, w, h] = scene.bounds; if (w > 0 && h > 0) boxes.push([x, y, x + w, y + h]); }
    const [l, t, r, b] = boxes.reduce((a, c) => [Math.min(a[0], c[0]), Math.min(a[1], c[1]), Math.max(a[2], c[2]), Math.max(a[3], c[3])], [Infinity, Infinity, -Infinity, -Infinity]);
    box = boxes.length ? [l, t, r - l, b - t] : [0, 0, 1, 1];
  }
  // A frame can be smaller than a unit. Only one without any size is given one.
  const [x, y] = box, [w, h] = [box[2], box[3]].map(side => (crop && side > 0 ? side : Math.max(side, 1)));
  // What lies wholly outside of a frame is not in the picture at all, so its words are not in the file either. The shadow
  // of something that is lifted reaches further than the thing, and stays.
  if (crop) nodes = nodes.filter(node => {
    const e = extent(node, measure), by = node.shapes.some(shape => shape.lift) ? SHADOW : 0;
    return e && e[0] - by <= x + w && e[2] + by >= x && e[1] - by <= y + h && e[3] + by >= y;
  });
  // How large things are that keep their size, such as the title: as on a window of 1440 by 900.
  const unit = width && height ? Math.min(width / 1440, height / 900) : width ? width / 1440 : height ? height / 900 : 1;
  // A crop is a frame that somebody has chosen, so it gets no margin unless one is asked for.
  let pad = padding ?? (crop ? 0 : Math.round(64 * unit));
  const head = title ? Math.round(27 * unit * 1.9) : 0;
  let scale = Math.min(width ? (width - 2 * pad) / w : Infinity, height ? (height - 2 * pad - head) / h : Infinity, limit ?? Infinity);
  if (!Number.isFinite(scale)) scale = 1;
  if (!(scale > 0)) { pad = 0; scale = Math.min(width ? width / w : Infinity, height ? Math.max(height - head, 1) / h : Infinity, limit ?? Infinity); }
  const { letters, side, wide } = heading(title, unit, pad, width, measure);
  // A drawing that is narrower than its title gets the room that the title needs.
  width ??= Math.ceil(Math.max(w * scale + 2 * pad, wide));
  height ??= Math.ceil(h * scale + 2 * pad + head);
  const origin = [(width - w * scale) / 2 - x * scale, head + (height - head - h * scale) / 2 - y * scale];
  return { nodes, crop: [x, y, w, h], cut: Boolean(crop), width, height, scale, origin, unit, padding: pad, head, letters, side };
}

// ---------- painting ----------
const tone = background => (background && background !== 'transparent' ? css(color(background)) : null);

/** How far the dots are apart in pixels, and where the first one is. They thin out as on the page. */
function dotted({ scale, origin, unit }) {
  let step = 32 * scale;
  while (step < 22 * unit) step *= 2;
  return { step, first: origin.map(v => ((v % step) + step) % step), size: 1.6 * unit };
}

/** Paints the nodes where the plan puts them. The context is one of a canvas, or a `Vector`. */
function paintNodes(ctx, plan) {
  ctx.save();
  ctx.translate(...plan.origin);
  ctx.scale(plan.scale, plan.scale);
  for (const node of plan.nodes) {
    ctx.save();
    ctx.translate(...node.at);
    for (const shape of node.shapes) {
      ctx.globalAlpha = 1;
      // Bodies in space are not painted here.
      DRAW[shape.shape]?.(ctx, shape, 1, plan.scale);
    }
    ctx.restore();
  }
  ctx.restore();
}

function paintTitle(ctx, plan, title) {
  if (!title) return;
  ctx.save();
  ctx.globalAlpha = 1;
  ctx.font = `420 ${plan.letters}px ${TITLE}`;
  ctx.textAlign = 'left';
  ctx.textBaseline = 'alphabetic';
  ctx.fillStyle = css(color('ink'));
  ctx.fillText(title, plan.side, plan.side * 0.75 + plan.letters);
  ctx.restore();
}

/** The frame of a crop on the picture, in pixels. */
const cutOut = ({ crop: [x, y, w, h], scale, origin }) => [origin[0] + x * scale, origin[1] + y * scale, w * scale, h * scale];

function makeCanvas(width, height) {
  if (globalThis.document?.createElement) return Object.assign(document.createElement('canvas'), { width, height });
  return new OffscreenCanvas(width, height);
}

/**
 * Waits for the pictures that these nodes show, so that the painter draws them and not the place it keeps for one that
 * is on its way. One that cannot be had is drawn as on the page, as a frame with a stroke through it. With `inside`
 * the bytes of each are fetched as well, for a file that has to hold them: they are returned by picture, as `data:`
 * addresses. Bytes that cannot be read while the picture itself is there are a mistake, not a hole in the file.
 */
async function gather(nodes, inside = false) {
  const held = new Map();
  await Promise.all(images.shownIn(nodes).map(async hash => {
    const image = await images.loaded(hash).catch(() => null);
    if (image && inside) held.set(image, await dataUrl(await images.bytes(hash)));
  }));
  return held;
}

const toBlob = (canvas, kind) => (canvas.convertToBlob ? canvas.convertToBlob({ type: kind }) : new Promise((done, fail) => canvas.toBlob(blob => (blob ? done(blob) : fail(new Error('The picture is too large for this browser.'))), kind)));

async function raster(scene, o) {
  const plan = layout(scene, o, o.measure);
  await gather(plan.nodes);
  const canvas = (o.canvas ?? makeCanvas)(plan.width, plan.height), ctx = canvas.getContext('2d');
  const back = tone(o.background);
  if (back) {
    ctx.fillStyle = back;
    ctx.fillRect(0, 0, plan.width, plan.height);
  }
  if (scene.dots && back && o.dots !== false) {
    const { step, first, size } = dotted(plan);
    ctx.fillStyle = css(color('ink/9'));
    ctx.beginPath();
    for (let x = first[0]; x < plan.width; x += step) for (let y = first[1]; y < plan.height; y += step) ctx.rect(x - size / 2, y - size / 2, size, size);
    ctx.fill();
  }
  ctx.save();
  if (plan.cut) {
    ctx.beginPath();
    ctx.rect(...cutOut(plan));
    ctx.clip();
  }
  paintNodes(ctx, plan);
  ctx.restore();
  paintTitle(ctx, plan, o.title);
  return toBlob(canvas, KINDS[o.format] ?? KINDS.png);
}

// ---------- fonts ----------
const loaded = new Map();

async function dataUrl(blob) {
  const bytes = new Uint8Array(await blob.arrayBuffer());
  let text = '';
  for (let i = 0; i < bytes.length; i += 0x8000) text += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return `data:${blob.type};base64,${btoa(text)}`;
}

/** The fonts a picture uses, as rules that carry the fonts themselves. `given` maps a family to its file as a data URL. */
async function faces(families, given) {
  if (given === false) return '';
  const rules = [];
  for (const family of families) {
    const [file, weights] = FACES[family];
    if (!given && !loaded.has(family)) {
      const answer = await fetch(new URL(file, import.meta.url));
      if (!answer.ok) throw new Error(`The font ${family} could not be read.`);
      loaded.set(family, await dataUrl(new Blob([await answer.arrayBuffer()], { type: 'font/ttf' })));
    }
    const url = given ? given[family] : loaded.get(family);
    if (url) rules.push(`@font-face{font-family:"${family}";src:url("${url}") format("truetype");font-weight:${weights}}`);
  }
  return rules.join('');
}

const familiesOf = (nodes, title) => [...new Set([...nodes.flatMap(node => node.shapes).filter(shape => shape.shape === 'text').map(shape => FAMILIES[shape.font] ?? FAMILIES.body), ...(title ? ['Newsreader'] : [])])];

// ---------- vectors ----------
/** The scene as the text of an SVG. Its shapes are the painter's own, so it shows what a picture of pixels shows. */
async function vector(scene, o) {
  if (scene.space) {
    // Bodies in space are lit and hide each other, which only their own renderer can show. Their picture is put inside.
    const [width, height] = sides(o, SIZES['2k']);
    const url = await dataUrl(await space(scene, { ...o, format: 'png', width, height }));
    return `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}"><image width="${width}" height="${height}" href="${url}"/></svg>`;
  }
  const plan = layout(scene, o, o.measure), ctx = new Vector(), back = tone(o.background);
  // A file cannot ask the canvas for a picture later, so it carries the bytes of every one it shows.
  ctx.pictures = await gather(plan.nodes, true);
  paintNodes(ctx, plan);
  let under = '', more = '', shapes = ctx.elements.join('');
  if (back) under += `<rect width="100%" height="100%"${ctx.filled(back)}/>`;
  if (scene.dots && back && o.dots !== false) {
    const { step, first, size } = dotted(plan), at = first.map(v => +(v - size / 2).toFixed(3));
    more += `<pattern id="dots" patternUnits="userSpaceOnUse" x="${at[0]}" y="${at[1]}" width="${+step.toFixed(3)}" height="${+step.toFixed(3)}"><rect width="${size}" height="${size}"${ctx.filled(css(color('ink/9')))}/></pattern>`;
    under += '<rect width="100%" height="100%" fill="url(#dots)"/>';
  }
  if (plan.cut) {
    const [x, y, w, h] = cutOut(plan).map(v => +v.toFixed(3));
    more += `<clipPath id="crop"><rect x="${x}" y="${y}" width="${w}" height="${h}"/></clipPath>`;
    shapes = `<g clip-path="url(#crop)">${shapes}</g>`;
  }
  ctx.elements = [shapes];
  paintTitle(ctx, plan, o.title);
  const fonts = await faces(familiesOf(plan.nodes, o.title), o.fonts);
  if (fonts) more = `<style>${fonts}</style>${more}`;
  return ctx.document({ width: plan.width, height: plan.height, more, under });
}

// ---------- a page ----------
/**
 * A page that shows the surface as it is and does nothing else: no script, no connection, nothing to load. Its fonts are
 * inside it. The drawing is made of shapes, so it is sharp in a window of any size and its words can be selected.
 */
async function page(scene, o) {
  const back = tone(o.background) ?? css(color('canvas')), ink = css(color('ink')), title = o.title ?? '';
  const less = { ...o, title: undefined, background: null, width: undefined, height: undefined, fonts: false };
  let picture, wide;
  if (scene.space) {
    const [width, height] = SIZES['2k'];
    picture = `<img alt="${escape(title || 'Canvas')}" src="${await dataUrl(await space(scene, { ...less, format: 'png', width, height, background: o.background ?? 'canvas' }))}">`;
    wide = '100%';
  } else {
    const plan = layout(scene, { ...less, padding: o.padding ?? 24 }, o.measure);
    picture = await vector(scene, { ...less, padding: o.padding ?? 24 });
    // As on the canvas, small drawings are not blown up to fill a large window.
    wide = `${Math.ceil(plan.width * 1.3)}px`;
  }
  const fonts = await faces(scene.space ? ['Newsreader'] : familiesOf(chosen(scene, o.keys), title), o.fonts);
  const dots = scene.dots && !scene.space ? `background-image:radial-gradient(circle,${css(color('ink/9'))} .8px,transparent 1.2px);background-size:32px 32px;` : '';
  const style = `${fonts}*{box-sizing:border-box;margin:0}html,body{height:100%}`
    + `body{background-color:${back};${dots}color:${ink};font:16px/1.45 Figtree,system-ui,sans-serif;overflow:hidden}`
    + 'h1{position:fixed;left:0;top:0;padding:26px 34px 0;max-width:60vw;font:420 27px/1.2 Newsreader,serif;letter-spacing:-.01em;text-wrap:balance}'
    + 'main{position:fixed;inset:84px 44px 44px;display:grid;place-items:center}'
    + `main>*{width:${wide};height:100%;max-width:100%;max-height:100%;object-fit:contain;overflow:visible}`
    // The floor of a space has no end, so its picture fills the window and fades out where it ends.
    + 'main.space{inset:0}main.space>*{-webkit-mask-image:linear-gradient(to right,transparent,#000 7%,#000 93%,transparent),linear-gradient(transparent,#000 7%,#000 93%,transparent);'
    + 'mask-image:linear-gradient(to right,transparent,#000 7%,#000 93%,transparent),linear-gradient(transparent,#000 7%,#000 93%,transparent);-webkit-mask-composite:source-in;mask-composite:intersect}';
  return '<!doctype html>\n<html lang="en">\n<head>\n<meta charset="utf-8">\n<meta name="viewport" content="width=device-width, initial-scale=1">\n'
    + `<meta name="generator" content="GRUVE Canvas">\n<link rel="icon" href="data:,">\n<title>${escape(title || 'Canvas')}</title>\n<style>${style}</style>\n</head>\n<body>\n`
    + `<main${scene.space ? ' class="space"' : ''}>${picture}</main>\n${title ? `<h1>${escape(title)}</h1>\n` : ''}</body>\n</html>\n`;
}

// ---------- space ----------
/**
 * A scene in three dimensions as its own renderer shows it, once everything has arrived and the camera has come to rest.
 * A crop means nothing there, because the surface has no flat coordinates: `render` refuses it. The margin is the
 * renderer's own, so `padding` does not count either.
 */
async function space(scene, o) {
  const { SpaceView, drawingSize, shrink } = await import('./space.js');
  const [width, height] = sides(o, SIZES['1080p']);
  const pixels = Math.min(width / 1440, height / 900), [w, h] = [width / pixels, height / pixels];
  const keep = scene.nodes.map(o.keys ? asked(new Set(o.keys)) : () => true);
  if (!keep.some(Boolean)) throw new Error('None of the things that were asked for is there.');
  // A still picture does not turn, and its labels belong to the nodes that are left.
  const still = { ...scene, nodes: scene.nodes.filter((_, i) => keep[i]), space: { ...scene.space, turn: false, spots: scene.space.spots.filter((_, i) => keep[i]) } };
  // The camera looks at what is left, not at the room that everything took.
  if (o.keys) Object.assign(still.space, room(still));
  const canvas = (o.canvas ?? makeCanvas)(width, height), ctx = canvas.getContext('2d'), back = tone(o.background);
  const view = new SpaceView('export');
  // All views in space draw on one place, which a picture in 4K makes far larger than the window needs it.
  const before = drawingSize();
  try {
    view.update(still, 0, false);
    // The page keeps the bottom free for the conversation. Here it is a margin like the ones at the sides.
    view.place([0, 0, w, h], 80);
    ctx.scale(pixels, pixels);
    if (back) {
      ctx.fillStyle = back;
      ctx.fillRect(0, 0, w, h);
    }
    // Long after everything began, so nothing is on its way any more.
    view.draw(ctx, 1e9, 1e9, { numbers: 0, pixels });
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    paintTitle(ctx, heading(o.title, pixels, 64 * pixels, width, o.measure), o.title);
  } finally {
    view.close();
    shrink(before);
  }
  return toBlob(canvas, KINDS[o.format] ?? KINDS.png);
}

/**
 * The room that the bodies of a scene take, as the server works it out for all of them: a tube takes its smooth course,
 * which leaves the box around its points in the bends, and the head of an arrow is wider than its rod.
 */
export function room({ nodes, space }) {
  const low = [Infinity, Infinity, Infinity], high = [-Infinity, -Infinity, -Infinity];
  const add = (point, by) => point.forEach((v, i) => { low[i] = Math.min(low[i], v - by[i]); high[i] = Math.max(high[i], v + by[i]); });
  nodes.forEach((node, n) => {
    let any = false;
    for (const shape of node.shapes) {
      if (shape.shape === 'solid') add(shape.center, shape.size.map(v => v / 2));
      else if (shape.shape === 'tube') {
        const by = (shape.thick / 2) * (shape.heads?.some(Boolean) ? 3.8 : 1);
        for (const point of smooth(shape.points, shape.closed)) add(point, [by, by, by]);
      }
      else continue;
      any = true;
    }
    // Words alone are where their label is.
    if (!any && space.spots[n]) add(space.spots[n], [0, 0, 0]);
  });
  return low[0] > high[0] ? { low: [-1, -1, -1], high: [1, 1, 1] } : { low, high };
}

/**
 * A picture of a scene, as a Blob.
 *
 * - `keys`: only these nodes, by their keys or by the names of their things. The picture is as large as they are.
 * - `crop`: [x, y, width, height] on the surface. Nothing outside of it is shown. What lies wholly outside is not in
 *   the file either; what reaches into it is there whole, words included, and only cut off for the eye. A scene in
 *   space has no flat surface, so a crop of one is refused.
 * - `width`, `height`: the size in pixels. With one of them the other follows, with none a unit is a pixel. A scene in
 *   space is 16 to 9 unless both are given. A page fits its window and takes no size.
 * - `padding`: the margin in pixels. What is shown is as large as fits inside and sits in the middle. A scene in space
 *   keeps the margin of its own renderer.
 * - `background`: a colour of the palette or `#rrggbb`, or `null` for none.
 * - `format`: `png` (also `jpeg`, `webp`), `svg`, or `html` for a page that needs nothing else.
 * - `title`: written into the corner, as on the page. `limit`: the most pixels a unit may become.
 * - `fonts`: `false` leaves them out of an SVG or a page, which then needs them installed.
 */
export async function render(scene, options = {}) {
  const o = { format: 'png', background: 'canvas', ...options };
  if (!KINDS[o.format]) throw new Error(`There is no export as ${o.format}.`);
  // A size that is not one would be drawn for ever, or not at all.
  for (const name of ['width', 'height', 'limit']) if (o[name] != null && !(Number.isFinite(o[name]) && o[name] > 0)) throw new Error(`The ${name} of a picture has to be above 0.`);
  if (o.padding != null && !(Number.isFinite(o.padding) && o.padding >= 0)) throw new Error('The padding of a picture cannot be below 0.');
  if (o.crop && (o.crop.length !== 4 || !o.crop.every(Number.isFinite) || !(o.crop[2] > 0 && o.crop[3] > 0))) throw new Error('A crop is [x, y, width, height], with a width and a height above 0.');
  if (o.crop && scene.space) throw new Error('A scene in space has no flat surface to crop.');
  if (o.format === 'html') return new Blob([await page(scene, o)], { type: KINDS.html });
  if (o.format === 'svg') return new Blob([await vector(scene, o)], { type: KINDS.svg });
  return scene.space ? space(scene, o) : raster(scene, o);
}

// ---------- the canvas that is shown ----------
let stage = null, views = null, tell = () => {};

const CHOICES = [
  { what: 'export-1080p', label: 'Picture', detail: '1080p', options: { format: 'png', size: '1080p' } },
  { what: 'export-2k', label: 'Picture', detail: '2K', options: { format: 'png', size: '2k' } },
  { what: 'export-4k', label: 'Picture', detail: '4K', options: { format: 'png', size: '4k' } },
  { what: 'export-html', label: 'Web page', detail: 'HTML', options: { format: 'html' } },
  { what: 'export-svg', label: 'Vector drawing', detail: 'SVG', options: { format: 'svg' } },
];

const fileName = (title, format, size) => `${(title || 'canvas').toLowerCase().replace(/[^\p{L}\p{N}]+/gu, '-').replace(/^-+|-+$/g, '') || 'canvas'}${format === 'png' ? `-${size}` : ''}.${format}`;

/**
 * Exports a surface that is shown, and gives back its Blob, or nothing if there is nothing to export.
 *
 * `format` and `size` (a name in `SIZES`) choose what it becomes. `surface` is the surface, by default the first one in
 * view. `download: false` keeps it from being saved as a file. Everything else goes to `render`: `keys`, `crop`,
 * `width`, `height`, `padding`, `background`.
 *
 * A flat surface is exported whole and fitted, wherever the camera of the window is. A scene in space is exported as the
 * person has turned it in this window, which is what they are looking at. `turned: false` shows it as it was set up.
 */
export async function exportCanvas({ format = 'png', size = '1080p', surface, download = true, turned = true, ...more } = {}) {
  const found = stage?.shown.find(s => surface === undefined || s.id === surface);
  if (!found || !found.scene.nodes.length) {
    tell('There is nothing to export yet.', 3000);
    return null;
  }
  const scene = turned ? asTurned(found.scene, views?.get(found.id)) : found.scene;
  // A part of the surface is not the surface, so it does not carry its title.
  const options = { format, title: more.keys || more.crop ? undefined : found.title || undefined, ...more };
  if (format !== 'svg' && format !== 'html' && !more.width && !more.height) {
    const [width, height] = SIZES[size] ?? SIZES['1080p'];
    // As on the page, a drawing of a few things does not fill the picture with them.
    Object.assign(options, { width, height, limit: more.limit ?? (1.6 * height) / 900 });
  }
  try {
    const blob = await render(scene, options);
    if (download) {
      const name = fileName(found.title, format, SIZES[size] ? size : '1080p'), link = document.createElement('a');
      link.href = URL.createObjectURL(blob);
      link.download = name;
      link.click();
      setTimeout(() => URL.revokeObjectURL(link.href), 60000);
      tell(`Saved ${name}`, 2500);
    }
    return blob;
  } catch (error) {
    console.error(error);
    tell(`That could not be exported. ${error.message}`, 7000);
    return null;
  }
}

/**
 * The scene as the view of a window shows it: a scene in space from where it has been turned to there. A flat scene is
 * the same from everywhere, and so is one that no view has shown yet.
 */
export function asTurned(scene, view) {
  const aim = view?.aim;
  if (!scene.space || !Number.isFinite(aim?.yaw) || !Number.isFinite(aim?.pitch)) return scene;
  return { ...scene, space: { ...scene.space, view: [aim.yaw, aim.pitch] } };
}

// The veil has no place of its own in the order of what is painted: it lies where it stands in the page, which is on
// the picture and under the words. See `choose`.
const STYLE = `
#export { position: fixed; inset: 0; display: grid; place-items: center; background: color-mix(in srgb, var(--canvas) 60%, transparent); opacity: 0; transition: opacity .2s; }
#export.on { opacity: 1; }
#export section { display: grid; gap: 4px; min-width: 330px; padding: 20px 16px 16px; border-radius: 22px; background: var(--panel); box-shadow: 0 10px 40px #0005; }
#export h2 { padding: 0 12px 10px; font: 420 24px/1.2 Newsreader, serif; letter-spacing: -.01em; }
#export button { display: flex; align-items: center; gap: 14px; height: 56px; padding: 0 16px 0 12px; border: 0; border-radius: 14px; background: none; color: var(--ink); font: 500 18px Figtree, sans-serif; text-align: left; cursor: pointer; }
#export button:hover, #export button:focus-visible { background: color-mix(in srgb, var(--ink) 9%, transparent); outline: none; }
#export kbd { display: grid; place-items: center; width: 28px; height: 28px; border-radius: 14px; background: var(--ink); color: var(--canvas); font: 700 15px Figtree, sans-serif; }
#export small { margin-left: auto; padding-left: 28px; color: var(--soft); font-size: 15px; }
#export p { padding: 10px 12px 0; color: var(--soft); font-size: 14px; }
`;

const LAYER = 20;
let sheet = null, said = '', pause = null, watch = null;

/**
 * The choice that was typed while the choice was open: its number, or what stands beside it. Dictation types a letter
 * every few milliseconds, so "4K" arrives as a 4 and a K, and means the picture in 4K and not the fourth choice.
 */
export function picked(text) {
  const word = bare(text);
  return (/^\d$/.test(word) ? CHOICES[Number(word) - 1] : CHOICES.find(({ detail }) => detail.toLowerCase() === word)) ?? null;
}

const bare = text => text.toLowerCase().replace(/[\s.,!]/g, '');

/** Whether what was typed so far can still become a choice. "2 more cards" cannot, from its third letter on. */
export function pending(text) {
  const word = bare(text);
  return word !== '' && /^\d/.test(word) && (picked(word) !== null || CHOICES.some(({ detail }) => detail.toLowerCase().startsWith(word)));
}

const above = () => [...document.querySelectorAll('[data-layer]')].some(other => Number(other.dataset.layer) > LAYER);

/** Closes the choice and gives the words that were held back for it to the field they were typed into. */
function release() {
  const held = said, words = document.getElementById('words');
  close();
  if (!held || !words) return;
  words.value += held;
  words.dispatchEvent(new Event('input', { bubbles: true }));
}

function settle() {
  const choice = !above() && picked(said);
  // What is no choice after all was meant as words, and is not lost.
  if (!choice) return release();
  close();
  exportCanvas(choice.options);
}

/** The choice of what to export. Each one is a large button, a number to press, and words to say. */
function choose() {
  if (sheet) return close();
  // Something that lies over where the choice would be comes first.
  if (above()) return;
  if (!document.getElementById('export-style')) document.head.append(Object.assign(document.createElement('style'), { id: 'export-style', textContent: STYLE }));
  const make = (tag, text, more = {}) => Object.assign(document.createElement(tag), { textContent: text, ...more });
  const box = make('section', '');
  box.append(make('h2', 'Export'));
  CHOICES.forEach(({ label, detail, options }, i) => {
    const button = make('button', '', { type: 'button' });
    button.append(make('kbd', String(i + 1)), make('span', label), make('small', detail));
    // The words keep the focus, as they do when the canvas is clicked.
    button.addEventListener('mousedown', event => event.preventDefault());
    button.addEventListener('click', () => { close(); exportCanvas(options); });
    box.append(button);
  });
  box.append(make('p', 'Press a number, or say “export 4K”.'));
  sheet = make('div', '', { id: 'export' });
  sheet.setAttribute('role', 'dialog');
  // Where it is among the things that lie over the canvas: Escape closes the topmost one only.
  sheet.dataset.layer = LAYER;
  sheet.setAttribute('aria-label', 'Export');
  sheet.append(box);
  sheet.addEventListener('mousedown', event => event.preventDefault());
  sheet.addEventListener('click', event => { if (event.target === sheet) close(); });
  // On the picture and under the words, as Home lies: the veil fills the window, and the buttons of the dock beside the
  // words must still be there to press while it does.
  const talk = document.getElementById('talk');
  if (talk) talk.before(sheet);
  else document.body.append(sheet);
  // Lists of this layer do not share the page: when another one opens, this one makes way.
  watch = new MutationObserver(() => { if ([...document.querySelectorAll('[data-layer]')].some(other => other !== sheet && Number(other.dataset.layer) === LAYER)) close(); });
  watch.observe(document.body, { childList: true, subtree: true, attributes: true, attributeFilter: ['data-layer'] });
  // One frame later, so that it fades in.
  requestAnimationFrame(() => sheet?.classList.add('on'));
}

function close() {
  clearTimeout(pause);
  [said, pause] = ['', null];
  watch?.disconnect();
  watch = null;
  sheet?.remove();
  sheet = null;
}

function key(event) {
  if ((event.ctrlKey || event.metaKey) && !event.shiftKey && !event.altKey && event.key.toLowerCase() === 'e') {
    // The browser has a use of its own for these keys, which takes the keyboard away. Held down they come again and
    // again, and that is still one press.
    event.preventDefault();
    event.stopImmediatePropagation();
    if (!event.repeat) choose();
    return;
  }
  if (!sheet || ['Control', 'Shift', 'Alt', 'Meta'].includes(event.key)) return;
  // Something that lies over the choice gets the keys first.
  if (above()) return;
  // A key chooses only from the empty field of the words, never while something is written there or elsewhere.
  const words = document.getElementById('words'), free = document.activeElement === words && !words.value;
  const typed = free && event.key.length === 1 && !event.ctrlKey && !event.metaKey && !event.altKey && !event.isComposing;
  if (typed && pending(said + event.key)) {
    // A number chooses, once it is clear that nothing follows it: see `picked`.
    event.preventDefault();
    event.stopImmediatePropagation();
    said += event.key;
    clearTimeout(pause);
    pause = setTimeout(settle, 160);
    return;
  }
  // Any other key is for the words, and the choice makes way for them. They begin with what was held back for it.
  if (event.key !== 'Escape') return release();
  close();
  event.preventDefault();
  event.stopImmediatePropagation();
}

/**
 * Dictation that puts its words into the field all at once presses no keys. What it puts into the empty field while the
 * choice is open is a choice if it is the number or the label of one, and words for the conversation if not. A
 * correction of words that are there is never a choice, and neither is a word that is still being composed.
 */
function heard(event) {
  const words = event.target;
  if (!sheet || said || words.id !== 'words' || above() || event.isComposing) return;
  clearTimeout(pause);
  const fresh = was === '' && ['insertText', 'insertFromPaste'].includes(event.inputType);
  if (!fresh || !pending(words.value)) return close();
  pause = setTimeout(() => {
    // Something that came to lie over the choice in the meantime keeps the words for itself.
    const choice = !above() && picked(words.value);
    close();
    if (!choice) return;
    words.value = '';
    words.dispatchEvent(new Event('input', { bubbles: true }));
    exportCanvas(choice.options);
  }, 160);
}

/** What stood in the field of the words before it changes. */
let was = null;
const changing = ({ target }) => { if (target.id === 'words') was = target.value; };

// A window that nobody looks at saves no file when another one is told to export.
const seen = act => () => { if (document.visibilityState === 'visible') act(); };

/** What the page needs of this: `words` are what it does when it is told in a word. */
export const pictures = {
  /** `notice(text, duration)` says something to the person. Control and E opens the choice from then on. */
  start({ notice }) {
    tell = notice;
    addEventListener('keydown', key, true);
    addEventListener('beforeinput', changing, true);
    addEventListener('input', heard, true);
  },
  /** Remembers the stage as it was last sent, and the views that show it. */
  see(message, shown) {
    stage = message;
    views = shown;
  },
  choose,
  close,
  words: { export: seen(choose), ...Object.fromEntries(CHOICES.map(({ what, options }) => [what, seen(() => { close(); exportCanvas(options); })])) },
};
