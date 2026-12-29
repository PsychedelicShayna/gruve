// Pictures: loads the ones a scene shows, once each, and takes the ones a person drops or pastes on the page.
// A picture is named by the hash of its bytes, and `/assets/HASH` gives those bytes, so nothing here ever goes stale.

/** Where the bytes of a picture are. The same origin as the page, so a canvas that drew one can still be read. */
export const url = hash => `/assets/${hash}`;

const known = new Map();   // hash → { image, state: 'loading' | 'ready' | 'gone' }
let wake = () => {};

/**
 * The picture, ready to be drawn. `null` while it is on its way, `false` if it cannot be had. Asking starts loading it,
 * once however often it is asked for, and what was said to `start` is called when it has come.
 */
export function picture(hash) {
  let entry = known.get(hash);
  if (!entry) {
    entry = { image: new Image(), state: 'loading' };
    known.set(hash, entry);
    entry.image.onload = () => { entry.state = 'ready'; wake(); };
    entry.image.onerror = () => { entry.state = 'gone'; wake(); };
    entry.image.decoding = 'async';
    entry.image.src = url(hash);
  }
  return entry.state === 'ready' ? entry.image : entry.state === 'gone' ? false : null;
}

/** The picture when it is there, for something that has to wait for it, such as an export. Rejects if it cannot be had. */
export function loaded(hash) {
  const now = picture(hash);
  if (now !== null) return now ? Promise.resolve(now) : Promise.reject(new Error(`no picture ${hash}`));
  const { image } = known.get(hash);
  return new Promise((resolve, reject) => {
    image.addEventListener('load', () => resolve(image), { once: true });
    image.addEventListener('error', () => reject(new Error(`no picture ${hash}`)), { once: true });
  });
}

/** The bytes of a picture, with their kind. */
export async function bytes(hash) {
  const response = await fetch(url(hash));
  if (!response.ok) throw new Error(`no picture ${hash}`);
  return response.blob();
}

/** A picture as a `data:` address, for a file that has to hold everything it shows. */
export async function dataUrl(hash) {
  const blob = await bytes(hash);
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result);
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(blob);
  });
}

/** Every picture the shapes of these nodes show, each once. */
export const shownIn = nodes => [...new Set(nodes.flatMap(node => node.shapes).filter(shape => shape.shape === 'image').map(shape => shape.asset))];

/** Gives the canvas a picture. Resolves to `{ asset, format, width, height, size }`, or rejects with words for the person. */
export async function upload(file) {
  let response;
  try {
    response = await fetch('/assets', { method: 'POST', headers: { 'content-type': 'application/octet-stream' }, body: file });
  } catch {
    throw new Error('The canvas is not running, so it could not take the picture.');
  }
  if (response.status === 413) throw new Error('That picture is too big for the canvas.');
  if (!response.ok) throw new Error(await response.text() || 'The canvas could not take the picture.');
  return response.json();
}

/** What a file's name says about its picture. Names that a camera or a clipboard gave say nothing. */
export function titleOf(name = '') {
  const words = name.replace(/\.[a-z0-9]+$/i, '').replace(/[_-]+/g, ' ').replace(/\s+/g, ' ').trim();
  const says = /[a-z]{3}/i.test(words) && !/^(image|img|dsc|pxl|screenshot|screen shot|photo|picture|untitled|unknown|clipboard|pasted)\b/i.test(words) && !/\d{4,}/.test(words);
  return says ? words.slice(0, 60) : '';
}

const GAP = 44;

/**
 * The edits that put pictures on a surface. Dropped ones go side by side from the point, the first centred on it.
 * Without a point the surface finds the room itself. Without a surface there is a board for them.
 */
export function placing(pictures, { surface, at } = {}) {
  let x = at?.[0];
  const edits = pictures.map(({ asset, size: [wide], title }, i) => {
    if (at && i) x += (pictures[i - 1].size[0] + wide) / 2 + GAP;
    return { kind: 'image', image: asset, ...(title && { title }), ...(at && { at: [Math.round(x), Math.round(at[1])] }), ...(surface && { surface }) };
  });
  return surface ? edits : [{ op: 'open', surface: 'pictures', module: 'board', title: 'Pictures' }, ...edits];
}

const isPicture = file => /^image\//.test(file.type) || /\.(png|jpe?g|webp|gif)$/i.test(file.name);

async function take(files, target, notice) {
  const taken = [];
  let problem = '';
  for (const file of files) {
    try {
      taken.push({ ...await upload(file), title: titleOf(file.name) });
    } catch (error) {
      problem = error.message;
    }
  }
  if (taken.length) {
    const response = await fetch('/edit', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(placing(taken, target)) }).catch(() => null);
    // The surface says in the assistant's words what it holds. A person needs to hear where pictures can go.
    if (!response?.ok) problem = response?.status === 422 ? 'This canvas cannot hold pictures. A board or a sketch can.' : 'The canvas could not place the picture.';
  }
  if (problem) notice(problem, 7000);
}

/**
 * Takes what is dropped or pasted. `where(x, y)` says what is at a point of the window, as `{ surface, at }`, and
 * `front()` which surface is in front, if any. `woke` is called when a picture can be drawn.
 */
export function start({ where, front, notice, woke }) {
  wake = woke;
  const carriesFiles = event => [...(event.dataTransfer?.types || [])].includes('Files');
  addEventListener('dragover', event => {
    if (!carriesFiles(event)) return;
    // Without this the browser leaves the canvas and shows the file instead.
    event.preventDefault();
    event.dataTransfer.dropEffect = 'copy';
  });
  addEventListener('drop', event => {
    if (!carriesFiles(event)) return;
    event.preventDefault();
    const files = [...event.dataTransfer.files].filter(isPicture);
    if (!files.length) return notice('Only pictures can be dropped on the canvas.', 5000);
    take(files, where(event.clientX, event.clientY), notice);
  });
  // Words that are pasted go where they always went.
  addEventListener('paste', event => {
    const files = [...(event.clipboardData?.files || [])].filter(isPicture);
    if (!files.length) return;
    event.preventDefault();
    take(files, { surface: front() }, notice);
  });
}
