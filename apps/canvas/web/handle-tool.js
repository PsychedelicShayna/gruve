// What can be done to things that are pointed at, on top of the default tool: several move together, a group or a
// column moves at all, and one thing with a size shows a grip at its corner. Everything else is left to that tool.
import { color, css } from './palette.js';

/** How far from the grip a press still takes it, on the screen. */
export const REACH = 26;
/** No thing gets smaller than this by hand, so that it stays easy to take hold of. */
export const LEAST = 40;
/** How far outside a thing the ring around it is drawn, on the screen. */
const RING = 7;

/** The nodes a view points at, as far as they are still there. */
function pointedNodes(view) {
  const nodes = [];
  for (const key of view.pointed ?? []) {
    const actor = view.actors?.get(key);
    if (actor && !actor.leaving) nodes.push(actor.node);
  }
  return nodes;
}

/**
 * What of a node has the size that a grip gives: all of it, and of a picture the picture itself. The title under a
 * picture is no part of its size, so the grip stands on the corner of the picture and the middle of the picture stays.
 */
export const sizedPart = node => node.shapes?.find(shape => shape.shape === 'image')?.rect ?? node.area;

/**
 * The grip of a view: there is one when exactly one thing is pointed at and that thing has a size. `at` is its place
 * on the screen, on the bottom right corner of the ring around the thing.
 */
export function grip(view) {
  const nodes = pointedNodes(view);
  if (nodes.length !== 1) return null;
  const [node] = nodes;
  if (node.part != null || view.handles?.[node.thing] !== 'size') return null;
  const [ax, ay, w, h] = sizedPart(node), [fx, fy, fw, fh] = view.frame, { x, y, zoom } = view.camera;
  const corner = [node.at[0] + ax + w, node.at[1] + ay + h];
  return { node, at: [(corner[0] - x) * zoom + fx + fw / 2 + RING, (corner[1] - y) * zoom + fy + fh / 2 + RING] };
}

/**
 * On the thing itself, and on any other thing that a drag would move, only the dot that is drawn takes the grip: a
 * small thing can still be clicked and moved, and so can a neighbour. The generous reach is for the ground around it.
 */
const DOT = 12;

const near = (view, [sx, sy], node) => {
  const found = view && grip(view);
  const reach = found && (node?.drag || node?.key === found.node.key) ? DOT : REACH;
  return found && Math.hypot(sx - found.at[0], sy - found.at[1]) <= reach ? found : null;
};

/** Whether a drag that begins on this node takes more than the default tool would: a group, a column, or several things. */
function taken(view, node) {
  if (!node?.thing || node.part != null || !view.pointed?.has(node.key)) return false;
  const moves = view.handles?.[node.thing] === 'move';
  return moves || (node.drag && view.pointed.size > 1);
}

/**
 * Wraps the default tool `base`. `send(message)` tells the server, `views()` gives the views that are shown,
 * `cursor(name, on)` shows what the pointer can do, and `wake()` asks for a new picture.
 */
export function handleTool(base, { send, views = () => [], cursor = () => {}, wake = () => {} }) {
  const carried = ({ view, node, grip: [gx, gy], with: others }, [x, y], live) =>
    send({ type: 'move', surface: view.id, id: node.thing, to: [x - gx, y - gy], live, with: others });
  /** The corner follows the pointer and the middle stays, so the thing is twice as wide as the pointer is far from it. */
  const sized = ({ view, node, centre, slack, least }, [x, y], live) => {
    const side = i => Math.max(least[i], Math.round(2 * Math.abs([x, y][i] - slack[i] - centre[i])));
    return send({ type: 'size', surface: view.id, id: node.thing, size: [side(0), side(1)], live });
  };
  const act = (own, world, live) => (own.kind === 'size' ? sized : carried)(own, world, live);
  return {
    ...base,
    down(point, gesture) {
      base.down?.(point, gesture);
      const { view, node, world, screen, button } = point;
      if (button !== 0) return;
      const held = near(view, screen, node);
      if (held) {
        const [ax, ay, w, h] = sizedPart(held.node), { at } = held.node;
        const centre = [at[0] + ax + w / 2, at[1] + ay + h / 2];
        // Where the press was beside the corner of the thing itself, so that the corner does not jump to the pointer.
        const slack = [world[0] - (at[0] + ax + w), world[1] - (at[1] + ay + h)];
        // A side that is already thinner than the least, such as a line of a plan, may stay as thin as it is.
        const least = [w, h].map(side => Math.min(LEAST, Math.round(side)));
        gesture.data.own = { kind: 'size', view, node: held.node, centre, slack, least };
      } else if (taken(view, node)) {
        const others = pointedNodes(view).filter(other => other.key !== node.key && other.thing && other.part == null);
        gesture.data.own = { kind: 'move', view, node, grip: [world[0] - node.at[0], world[1] - node.at[1]], with: [...new Set(others.map(other => other.thing))] };
      }
    },
    move(point, gesture) {
      const { own } = gesture.data;
      if (!own) return base.move?.(point, gesture);
      cursor(own.kind === 'size' ? 'size' : 'grabbing', true);
      own.at = point.world;
      act(own, point.world, true);
      wake();
    },
    up(point, gesture) {
      const { own } = gesture.data;
      // A click on a thing still points, and takes that back. One on the grip means nothing.
      if (!own || (!gesture.moved && own.kind === 'move')) return base.up?.(point, gesture);
      if (gesture.moved) act(own, point.world, false);
      cursor('grabbing', false);
      cursor('size', false);
    },
    cancel(point, gesture) {
      const { own } = gesture.data;
      if (!own) return base.cancel?.(point, gesture);
      // Where it was let go is where it stays, like a thing that the default tool moves.
      const at = point?.world ?? own.at;
      if (gesture.moved && at) act(own, at, false);
      cursor('grabbing', false);
      cursor('size', false);
    },
    hover(point) {
      const held = Boolean(near(point.view, point.screen, point.node));
      cursor('size', held);
      if (held) return cursor('grab', false);
      base.hover?.(point);
      if (point.view && taken(point.view, point.node)) cursor('grab', true);
    },
    leave() {
      cursor('size', false);
      base.leave?.();
    },
    draw(ctx, look) {
      base.draw?.(ctx, look);
      for (const view of views()) {
        const found = grip(view);
        if (!found) continue;
        const [fx, fy, fw, fh] = view.frame;
        ctx.save();
        ctx.beginPath();
        ctx.rect(fx, fy, fw, fh);
        ctx.clip();
        ctx.beginPath();
        ctx.arc(found.at[0], found.at[1], 9, 0, Math.PI * 2);
        ctx.fillStyle = css(color('ink'));
        ctx.fill();
        ctx.lineWidth = 2;
        ctx.strokeStyle = css(color('canvas'));
        ctx.stroke();
        ctx.restore();
      }
    },
  };
}
