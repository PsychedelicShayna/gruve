// The tool that is there by default: a drag moves a thing that can be moved, or else the view, and a click points.

/**
 * `send(message)` tells the server, `point({ view, key })` points at a thing or at nothing, `cursor(name, on)` shows
 * what the pointer can do, and `wake()` asks for a new picture.
 */
export function moveTool({ send, point, cursor = () => {}, wake = () => {} }) {
  const moved = ({ view, node, grip }, [x, y], live) => send({ type: 'move', surface: view.id, id: node.thing, to: [x - grip[0], y - grip[1]], live });
  return {
    down({ view, node, world, screen, button }, gesture) {
      // Only the main button takes a thing. Any other moves the view.
      const taken = button === 0 ? node : null;
      gesture.data = {
        view,
        key: taken?.key,
        node: taken?.drag ? taken : null,
        grip: taken && [world[0] - taken.at[0], world[1] - taken.at[1]],
        last: screen,
      };
    },
    move({ screen, world }, { data }) {
      cursor('grabbing', true);
      data.at = world;
      if (data.node) return moved(data, world, true);
      data.view.pan(screen[0] - data.last[0], screen[1] - data.last[1]);
      data.last = screen;
      wake();
    },
    up({ world }, { data, moved: dragged }) {
      if (dragged && data.node) moved(data, world, false);
      else if (!dragged) point(data);
      cursor('grabbing', false);
    },
    cancel(at, { data, moved: dragged }) {
      // Where the thing was let go is where it stays, also if the browser took the pointer away. Without a point, another
      // tool took over in the middle of the drag, and the thing stays where it was last.
      if (dragged && data.node) moved(data, at?.world ?? data.at, false);
      cursor('grabbing', false);
    },
    hover({ node }) { cursor('grab', Boolean(node?.drag)); },
    leave() { cursor('grab', false); },
  };
}
