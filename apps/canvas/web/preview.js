// A small, still picture of a scene, for places that show a canvas without opening it.
import { View } from './painter.js';

/** How far the camera stands off so that `bounds` fills a box of `w` by `h` with some air around it. */
export function framing([x, y, bw, bh], w, h, air = 14) {
  const zoom = Math.min((w - 2 * air) / Math.max(bw, 1), (h - 2 * air) / Math.max(bh, 1), 1.3);
  return { x: x + bw / 2, y: y + bh / 2, zoom: Math.max(zoom, 0.00001) };
}

/** Draws `scene` into `canvas` as it looks when everything has arrived. */
export function preview(canvas, scene) {
  const pixels = globalThis.devicePixelRatio || 1;
  const [w, h] = [canvas.clientWidth || 320, canvas.clientHeight || 200];
  Object.assign(canvas, { width: Math.round(w * pixels), height: Math.round(h * pixels) });
  const ctx = canvas.getContext('2d');
  ctx.setTransform(pixels, 0, 0, pixels, 0, 0);
  ctx.clearRect(0, 0, w, h);
  const view = new View('preview');
  // Dots say that a surface goes on, which a small picture of all of it does not.
  view.update({ ...scene, dots: false }, 0, true);
  view.place([0, 0, w, h], 0);
  view.camera = framing(scene.bounds, w, h);
  view.aim = { ...view.camera };
  // Long after everything has come in, so nothing is caught on its way.
  view.draw(ctx, 1e9, 1e9, { numbers: 0, pixels });
}
