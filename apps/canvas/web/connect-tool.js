// The tool that draws a link by hand: drag from one thing to another, or click the first and then the second. The link
// is one edit, the same the assistant would make, so it is saved, told to the assistant and undone like any other.
import { color, css } from './palette.js';

/** How far from a thing, in pixels on the screen, a pointer still means it. Generous, for hands that cannot aim. */
export const REACH = 26;

const onScreen = (view, [x, y]) => {
  const [fx, fy, fw, fh] = view.frame, { camera } = view;
  return [(x - camera.x) * camera.zoom + fx + fw / 2, (y - camera.y) * camera.zoom + fy + fh / 2];
};

/** The box of a node on the screen: left, top, width, height. */
export function box(view, { at, area: [x, y, w, h] }) {
  const [left, top] = onScreen(view, [at[0] + x, at[1] + y]);
  return [left, top, w * view.camera.zoom, h * view.camera.zoom];
}

const holds = ([x, y, w, h], [ox, oy, ow, oh]) => ox >= x && oy >= y && ox + ow <= x + w && oy + oh <= y + h;
const away = ([x, y, w, h], [px, py]) => Math.hypot(Math.max(x - px, 0, px - x - w), Math.max(y - py, 0, py - y - h));

/** Whether a link can begin or end at what an actor shows: a whole thing, but not another link. */
const end = ({ node, leaving }) => !leaving && node.thing && node.part == null && node.shapes[0]?.shape !== 'curve';

/** What a link can begin or end at: whole things, but not other links. */
export function ends(view) {
  return [...view.actors.values()].filter(end).map(({ node }) => node);
}

/** Whether any of a box shows in the frame of its view. Its right and bottom edges belong to the neighbour. */
const shows = ({ frame: [fx, fy, fw, fh] }, [x, y, w, h]) => x < fx + fw && y < fy + fh && x + w > fx && y + h > fy;

/**
 * The thing a point on the screen means: the smallest one it is in, or else the nearest within reach. With `from`, the
 * thing a link from there can go to: not itself, and not what it lies in or what lies in it, such as its own group.
 */
export function meant(view, screen, from) {
  const mine = from && box(view, from);
  const near = [];
  for (const node of ends(view)) {
    const at = box(view, node);
    // What the frame hides altogether cannot be meant: nobody sees it, or the ring around it.
    if (!shows(view, at)) continue;
    if (from && node.key !== from.key && (holds(at, mine) || holds(mine, at))) continue;
    const score = [away(at, screen), at[2] * at[3]];
    if (score[0] <= REACH) near.push({ node, at, score });
  }
  let found = null, best = [Infinity, Infinity];
  for (const { node, at, score } of near) {
    // A thing within reach is meant before the group it lies in, also where the point is in the group and beside the thing.
    if (near.some(other => other.score[1] < score[1] && holds(at, other.at))) continue;
    // What is painted later lies on top, so of two alike the later one is meant.
    if (score[0] < best[0] || (score[0] === best[0] && score[1] <= best[1])) [found, best] = [node, score];
  }
  return found && found.key === from?.key ? null : found;
}

/** Where the way from the middle of a box towards a point leaves the box. */
export function edge([x, y, w, h], [px, py]) {
  const [cx, cy] = [x + w / 2, y + h / 2], [dx, dy] = [px - cx, py - cy];
  if (!dx && !dy) return [cx, cy];
  const t = Math.min(dx ? w / 2 / Math.abs(dx) : Infinity, dy ? h / 2 / Math.abs(dy) : Infinity);
  return [cx + dx * Math.min(t, 1), cy + dy * Math.min(t, 1)];
}

/**
 * `save(edit)` makes the edit and resolves to what went wrong, or to nothing. `say(text, ms)` tells the person something
 * quietly. `views()` are the views on the page, `cursor(name, on)` shows what the pointer does, `wake()` asks for a picture.
 */
export function connectTool({ save, say = () => {}, views = () => [], cursor = () => {}, wake = () => {} }) {
  const applies = view => view?.module === 'board';
  let from = null;   // { view, key }: where the link begins, taken by a press or by a first click
  let at = null;     // where the pointer is on the screen
  let over = null;   // { view, key }: the thing the pointer means now

  const node = (view, key) => {
    const actor = view.actors.get(key);
    // Under the same name a thing may have become a link in the meantime, and a link is no end.
    return actor && end(actor) ? actor.node : null;
  };
  /** The thing the link begins at, unless it has gone in the meantime. */
  const begun = () => {
    const found = from && views().includes(from.view) && node(from.view, from.key);
    if (!found) from = null;
    return found || null;
  };
  const forget = () => { from = null; over = null; wake(); };
  /** The thing a point means, on a board and where the board shows: a gesture goes on outside of its view's frame. */
  const find = ({ view, screen }, first) => {
    if (!applies(view)) return undefined;
    const [x, y, w, h] = view.frame;
    if (screen[0] < x || screen[1] < y || screen[0] >= x + w || screen[1] >= y + h) return undefined;
    return meant(view, screen, first)?.key;
  };
  const look = point => {
    const { view } = point;
    at = point.screen;
    const first = begun();
    // A link stays on its own surface.
    const key = !first || view === from.view ? find(point, first) : undefined;
    over = key === undefined ? null : { view, key };
    wake();
    return key ?? null;
  };
  const connect = async (view, a, b) => {
    const problem = await save({ kind: 'link', surface: view.id, from: a.thing, to: b.thing });
    if (problem) say(problem, 7000);
  };

  return {
    enter() {
      if (!views().some(applies)) {
        say('Connecting works on boards, and there is none in view.', 4000);
        return false;
      }
      cursor('link', true);
      say('Connect: drag from one thing to another, or click one and then the other. Escape leaves.', 6000);
    },
    leave() {
      cursor('link', false);
      forget();
      at = null;
      say('Connecting is off.', 1500);
    },
    down(point, gesture) {
      if (!applies(point.view)) {
        say('Connecting works on boards, and this is not one.', 4000);
        return;
      }
      // Only the main button draws. The others move the view, as they always do.
      const main = !point.button;
      // `on` is the thing that was pressed, and `press` the one a link from the first thing can go to.
      gesture.data = { last: point.screen, on: main ? find(point, null) ?? null : null, press: main ? look(point) : null };
      // Another button never draws, however little it moves, and so it keeps what was clicked.
      if (!main) gesture.data.drag = 'pan';
      if (gesture.data.on && !begun()) {
        from = { view: point.view, key: gesture.data.on };
        gesture.data.began = true;
        look(point);
      }
    },
    move(point, { data }) {
      if (!data.last) return;
      // What a drag is, is settled once, when it begins: from a thing it draws a link from that thing, whatever was
      // clicked before, and from nothing it moves the view and keeps what was clicked.
      if (!data.drag) {
        data.drag = data.on ? 'link' : 'pan';
        if (data.on && !data.began) from = { view: point.view, key: data.on };
      }
      if (data.drag === 'link') return begun() ? look(point) : undefined;
      point.view.pan(point.screen[0] - data.last[0], point.screen[1] - data.last[1]);
      data.last = point.screen;
      wake();
    },
    up(point, { data, moved }) {
      if (!data.last || data.drag === 'pan') return;
      // A click on the first thing only takes it.
      if (!moved && data.began) return;
      // Everything else ends at a second thing, or takes the first one back. A click means the thing that was pressed,
      // also when the hand trembled on to its neighbour; a drag means the thing it is let go at.
      const first = begun(), target = first && (moved ? look(point) : data.press);
      const second = target && node(from.view, target);
      if (second) connect(from.view, first, second);
      forget();
    },
    cancel(_, { data }) { if (data.drag !== 'pan') forget(); },
    hover: look,
    draw(ctx) {
      const first = begun();
      if (!at || (!first && !over)) return;
      const view = first ? from.view : over.view;
      if (!views().includes(view)) return;
      const target = over && node(view, over.key);
      if (!first && !target) return;
      const [fx, fy, fw, fh] = view.frame, hue = css(color('rose'));
      ctx.save();
      ctx.beginPath();
      ctx.rect(fx, fy, fw, fh);
      ctx.clip();
      ctx.strokeStyle = hue;
      ctx.fillStyle = hue;
      ctx.lineCap = 'round';
      const ring = ([x, y, w, h]) => {
        ctx.lineWidth = 2.5;
        ctx.setLineDash([]);
        ctx.beginPath();
        ctx.roundRect(x - 5, y - 5, w + 10, h + 10, 14);
        ctx.stroke();
      };
      if (target) ring(box(view, target));
      if (first) {
        const start = box(view, first);
        ring(start);
        // Towards a thing the line is whole and ends at it. Towards nothing yet, it is dashed and follows the pointer.
        const aim = target ? edge(box(view, target), [start[0] + start[2] / 2, start[1] + start[3] / 2]) : at;
        const [x, y] = edge(start, aim), length = Math.hypot(aim[0] - x, aim[1] - y);
        if (length > 4 && away(start, aim) > 0) {
          const [ux, uy] = [(aim[0] - x) / length, (aim[1] - y) / length], head = Math.min(13, length / 2);
          ctx.lineWidth = 3;
          ctx.setLineDash(target ? [] : [2, 9]);
          ctx.beginPath();
          ctx.moveTo(x, y);
          ctx.lineTo(aim[0] - ux * head * 0.6, aim[1] - uy * head * 0.6);
          ctx.stroke();
          ctx.beginPath();
          ctx.moveTo(aim[0], aim[1]);
          ctx.lineTo(aim[0] - ux * head - uy * head * 0.5, aim[1] - uy * head + ux * head * 0.5);
          ctx.lineTo(aim[0] - ux * head + uy * head * 0.5, aim[1] - uy * head - ux * head * 0.5);
          ctx.fill();
        }
      }
      ctx.restore();
    },
  };
}
