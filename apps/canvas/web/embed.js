// Embeds: a board shows another surface in a frame. The server composes the picture; a page only has to know which
// surface a frame shows, to open it.

/**
 * The surface that the embed under a point on the screen shows, or `null` where there is none. The whole frame counts,
 * because what is drawn inside it names no thing and lets the pointer through to the frame.
 */
export function sourceAt(view, sx, sy) {
  const thing = view?.hit?.(sx, sy)?.thing, embeds = view?.embeds;
  return thing != null && embeds && Object.hasOwn(embeds, thing) ? embeds[thing] : null;
}
