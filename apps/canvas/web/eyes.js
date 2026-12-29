// Pictures for the assistant. The server cannot draw, so it sends a scene and says which part of it to draw, and this
// page draws that off its screen and sends the picture back. Nothing shows while that happens.
//
// to the page:   {type: 'render', id, surface, scene, options: {crop, padding, width, height, format}}
// from the page: {type: 'rendered', id, mime, data, width, height, theme} or {type: 'rendered', id, error}

/** The most letters of base64 that are sent. The server takes a few more, and nothing above that. */
export const LONGEST = 700_000;
/** Bytes turned into letters at a time. A multiple of three, so that the pieces join without padding between them. */
const PIECE = 24_576;

export async function base64(blob) {
  const bytes = new Uint8Array(await blob.arrayBuffer());
  let text = '';
  for (let at = 0; at < bytes.length; at += PIECE) text += btoa(String.fromCharCode(...bytes.subarray(at, at + PIECE)));
  return text;
}

/**
 * Answers a request for a picture. `render` is the one of `export.js`, which waits for the pictures a scene shows and
 * does not look at the camera, so every page draws the same but for its theme. A picture that is too long to pass on
 * is drawn again smaller, twice at most. Returns whether the message was such a request.
 */
export async function answer(message, send, render, theme) {
  if (message?.type !== 'render') return false;
  const { id, scene, options = {} } = message;
  try {
    let { width, height } = options;
    for (let tries = 0; ; tries++) {
      const blob = await render(scene, { ...options, width, height });
      const data = await base64(blob);
      if (data.length <= LONGEST) {
        send({ type: 'rendered', id, mime: blob.type, data, width, height, theme: theme?.() });
        return true;
      }
      if (tries === 2) throw new Error('The picture is too large to pass on, even when it is drawn smaller.');
      [width, height] = [width, height].map(side => Math.max(16, Math.round(side * 0.7)));
    }
  } catch (problem) {
    send({ type: 'rendered', id, error: String(problem?.message ?? problem) });
  }
  return true;
}
