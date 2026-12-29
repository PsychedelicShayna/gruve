// The viewport: keeps the connection, gives every shown surface a frame, and turns pointer and keys into messages.
import { color, css, setTheme } from './palette.js';
import { View } from './painter.js';
import { Listener } from './mentions.js';
import { returned } from './returned.js';
import { SpaceView } from './space.js';
import { talk } from './talk.js';
import { voice } from './voice.js';
import { live } from './live.js';
import { home } from './home.js';

const $ = id => document.getElementById(id);
const canvas = $('canvas'), ctx = canvas.getContext('2d');
const views = new Map();
let shown = [], surfaces = [], doc;
let numbers = 0, numbersAim = 0, numbersKept = false;
let drawing = false, last = 0;
/** What is talked about lights up at that moment. */
const listener = new Listener(({ surface, key }) => { views.get(surface)?.light(key); wake(); });

// ---------- theme ----------
const prefersLight = matchMedia('(prefers-color-scheme: light)');
const wear = theme => { setTheme(theme); talk.recolour(); wake(); };
setTheme(localStorage.getItem('theme') || (prefersLight.matches ? 'light' : 'dark'));

// ---------- connection ----------
let socket, retry = 400;
function connect() {
  socket = new WebSocket(`ws://${location.host}/live`);
  socket.binaryType = 'arraybuffer';
  socket.onopen = () => { retry = 400; notice(''); };
  socket.onmessage = ({ data }) => {
    if (data instanceof ArrayBuffer) return voice.play(data);
    const message = JSON.parse(data);
    if (message.type === 'voice') return voice.hear(message);
    if (message.type === 'live') return live.hear(message);
    if (message.type === 'stage') update(message);
    if (message.type === 'aim') { views.get(message.surface)?.aimed?.(message); wake(); }
    if (message.type === 'problem') notice(message.text, 7000);
    if (message.type === 'do') DO[message.what]?.();
    // The assistant has them now. Words that act by themselves leave them.
    if (message.taken) unpoint();
    // Words come back together with what they pointed at, unless the person is already saying something else.
    if (message.type === 'unsaid') takeBack(message);
    talk.hear(message);
  };
  socket.onclose = () => {
    voice.lost();
    live.lost();
    notice('The canvas is not running. Reconnecting…');
    setTimeout(connect, retry);
    retry = Math.min(retry * 1.6, 5000);
  };
}

/** Several that come back one after the other are said again together. */
function takeBack({ text, pointed: at, view }) {
  if (!talk.takeBack(text, returned.text)) return;
  returned.add({ text, pointed: at, view });
  views.forEach(view => view.pointed.clear());
  for (const { surface, id, part } of returned.pointed) views.get(surface)?.pointAt(id, part);
  live.point(pointed());
  wake();
}

/** What a viewport does by itself when it is told in a word. */
const DO = {
  numbers: () => { numbersKept = true; look(); },
  'no-numbers': () => { numbersKept = false; look(); },
  fit: () => { shown.forEach(id => views.get(id).fit()); wake(); },
  light: () => { localStorage.setItem('theme', 'light'); wear('light'); },
  aloud: () => { voice.turn(true); notice('Voice on', 1500); },
  // Whoever says "mute" to the live voice wants it to be quiet, and not to go on listening.
  silent: () => { if (live.state !== 'off') return live.hangUp(); voice.turn(false); notice('Voice off', 1500); },
  // A page that nobody looks at must not open the microphone.
  call: () => { if (document.visibilityState === 'visible') live.call(); },
  'hang-up': () => live.hangUp(),
  dark: () => { localStorage.setItem('theme', 'dark'); wear('dark'); },
  home: () => home.show(),
  'no-home': () => home.leave(),
};

/** Returns whether there is a connection to send it on, and `'here'` for words that the page carried out itself. */
function send(message) {
  if (socket?.readyState !== WebSocket.OPEN) return false;
  if (message.type === 'say' && home.said(message.text)) return 'here';
  // Which canvas this is about, in case another one is opened before it arrives.
  socket.send(JSON.stringify({ ...message, doc }));
  return true;
}

let noticeTimer;
function notice(text, duration) {
  clearTimeout(noticeTimer);
  if (text) $('notice').textContent = text;
  $('notice').classList.toggle('on', Boolean(text));
  if (text && duration) noticeTimer = setTimeout(() => notice(''), duration);
}

// ---------- surfaces ----------
function update(message) {
  const now = performance.now();
  // Another canvas shares nothing with this one, not even where the same name stood.
  if (message.doc !== doc) {
    views.forEach(view => view.close());
    views.clear();
    // A drag or dictated words that were under way were for the canvas that is gone, and the words stay to be sent.
    if (held) { canvas.releasePointerCapture?.(held.pointer); canvas.classList.remove('grabbing'); held = null; }
    if (doc !== undefined) { talk.wait(); returned.moved(); }
  }
  doc = message.doc;
  home.stage(message);
  shown = message.shown.map(s => s.id);
  surfaces = message.surfaces;
  const drop = id => { views.get(id)?.close(); views.delete(id); };
  for (const id of views.keys()) if (!shown.includes(id)) drop(id);
  for (const { id, scene, names } of message.shown) {
    // The same name can come back as something else.
    const Kind = scene.space ? SpaceView : View;
    if (views.get(id)?.constructor !== Kind) { drop(id); views.set(id, new Kind(id)); }
    views.get(id).update(scene, now, message.live);
    views.get(id).names = names;
  }
  listener.among(message.shown.flatMap(({ id }) => views.get(id).things()));
  $('titles').replaceChildren(...message.shown.map(({ title }) => Object.assign(document.createElement('h1'), { textContent: title })));
  for (const view of views.values()) for (const key of view.pointed) if (!view.meaning(key)) view.pointed.delete(key);
  live.point(pointed());
  $('welcome').classList.toggle('on', message.shown.every(s => !s.title && !s.scene.nodes.length));
  document.title = message.shown[0]?.title ? `${message.shown[0].title} · GRUVE Canvas` : 'GRUVE Canvas';
  arrange();
}

/** One surface fills the window, two share it, and more line up beside or below the first. */
function frames(count, w, h) {
  if (count < 2) return [[0, 0, w, h]];
  const wide = w >= h, first = count === 2 ? 0.5 : 0.62, rest = count - 1;
  return Array.from({ length: count }, (_, i) => {
    if (wide) return i ? [w * first, (h / rest) * (i - 1), w * (1 - first), h / rest] : [0, 0, w * first, h];
    return i ? [(w / rest) * (i - 1), h * first, w / rest, h * (1 - first)] : [0, 0, w, h * first];
  });
}

function arrange() {
  const all = frames(shown.length, innerWidth, innerHeight);
  shown.forEach((id, i) => {
    const [, y, , h] = all[i];
    const view = views.get(id);
    // At least half of a frame stays for the picture. A caption that comes or goes during a drag must not move it.
    view.place(all[i], held?.moved ? view.floor : y + h < innerHeight ? 44 : Math.min(h / 2, talk.height()));
    const title = $('titles').children[i];
    title.style.transform = `translate(${all[i][0]}px, ${all[i][1]}px)`;
    title.classList.toggle('small', shown.length > 1);
  });
  wake();
}

// ---------- drawing ----------
function wake() {
  if (drawing) return;
  drawing = true;
  last = performance.now();
  requestAnimationFrame(draw);
}

function draw() {
  // If something goes wrong here, the next change draws again instead of finding the drawing stuck.
  drawing = false;
  const pixels = devicePixelRatio || 1;
  const [w, h] = [Math.round(innerWidth * pixels), Math.round(innerHeight * pixels)];
  if (canvas.width !== w || canvas.height !== h) Object.assign(canvas, { width: w, height: h });
  ctx.setTransform(pixels, 0, 0, pixels, 0, 0);
  ctx.fillStyle = css(color('canvas'));
  ctx.fillRect(0, 0, innerWidth, innerHeight);
  // The clock used by messages can be a moment ahead of the frame's own time.
  const clock = performance.now(), elapsed = Math.min(clock - last, 60);
  last = clock;
  numbers += (numbersAim - numbers) * (1 - Math.exp(-elapsed / 70));
  let moving = Math.abs(numbersAim - numbers) > 0.01;
  for (const id of shown) moving = views.get(id).draw(ctx, clock, elapsed, { numbers, pixels }) || moving;
  if (shown.length > 1) divide();
  drawing = moving;
  if (moving) requestAnimationFrame(draw);
}

function divide() {
  ctx.strokeStyle = css(color('ink/12'));
  ctx.lineWidth = 1;
  for (const id of shown.slice(1)) {
    const [x, y, w, h] = views.get(id).frame;
    ctx.beginPath();
    if (x > 1) { ctx.moveTo(x, y + 18); ctx.lineTo(x, y + h - 18); }
    if (y > 1) { ctx.moveTo(x + 18, y); ctx.lineTo(x + w - 18, y); }
    ctx.stroke();
  }
}

// ---------- pointer ----------
const viewAt = (x, y) => shown.map(id => views.get(id)).find(({ frame: [fx, fy, w, h] }) => x >= fx && y >= fy && x < fx + w && y < fy + h);
let held = null;

// A click does not take the focus from the words, not even for a moment, in which dictated ones would be lost.
canvas.addEventListener('mousedown', event => event.preventDefault());
canvas.addEventListener('pointerdown', event => {
  const view = viewAt(event.clientX, event.clientY);
  // The right button opens a menu, which can swallow its release.
  if (!view || held || event.button === 2) return;
  canvas.setPointerCapture(event.pointerId);
  const node = event.button === 0 ? view.hit(event.clientX, event.clientY) : null;
  const [x, y] = view.toSurface(event.clientX, event.clientY);
  held = { pointer: event.pointerId, view, x: event.clientX, y: event.clientY, moved: false, key: node?.key, node: node?.drag ? node : null, grip: node && [x - node.at[0], y - node.at[1]] };
});

canvas.addEventListener('pointermove', event => {
  if (!held) {
    const node = viewAt(event.clientX, event.clientY)?.hit(event.clientX, event.clientY);
    canvas.classList.toggle('grab', Boolean(node?.drag));
    return;
  }
  if (event.pointerId !== held.pointer) return;
  const [dx, dy] = [event.clientX - held.x, event.clientY - held.y];
  // A trembling hand is not a drag.
  if (!held.moved && Math.hypot(dx, dy) < 6) return;
  held.moved = true;
  canvas.classList.add('grabbing');
  if (held.node) {
    moveHeld(event, true);
  } else {
    held.view.pan(dx, dy);
    Object.assign(held, { x: event.clientX, y: event.clientY });
    wake();
  }
});

function moveHeld(event, live) {
  const [x, y] = held.view.toSurface(event.clientX, event.clientY);
  send({ type: 'move', surface: held.view.id, id: held.node.thing, to: [x - held.grip[0], y - held.grip[1]], live });
}

for (const name of ['pointerup', 'pointercancel']) {
  canvas.addEventListener(name, event => {
    if (event.pointerId !== held?.pointer) return;
    if (held.moved && held.node) moveHeld(event, false);
    else if (!held.moved && event.type === 'pointerup') point(held);
    held = null;
    arrange();
    canvas.classList.remove('grabbing');
  });
}

/** A click points at a thing, so that "this" has a meaning. Another click takes it back. */
function point({ view, key }) {
  returned.forget();
  if (!key) views.forEach(v => v.pointed.clear());
  else if (!view.pointed.delete(key)) view.pointed.add(key);
  talk.linger();
  live.point(pointed());
  wake();
}

/** What the person points at, in the words of the server. */
const pointed = () => [...views.values()].flatMap(view => [...view.pointed].map(key => ({ surface: view.id, ...view.meaning(key) })));

/** The assistant has been told what this was. */
function unpoint() {
  views.forEach(view => view.pointed.clear());
  live.point(pointed());
  wake();
}

canvas.addEventListener('wheel', event => {
  event.preventDefault();
  const view = viewAt(event.clientX, event.clientY);
  if (!view) return;
  if (event.shiftKey) view.pan(-(event.deltaX || event.deltaY), 0);
  else view.zoom(Math.exp(-event.deltaY * (event.ctrlKey ? 0.01 : 0.0016)), event.clientX, event.clientY);
  wake();
}, { passive: false });

canvas.addEventListener('dblclick', event => {
  viewAt(event.clientX, event.clientY)?.fit();
  wake();
});

// ---------- words ----------
/** The numbers show as long as the person is putting something into words, which is when they are needed. */
function look() {
  numbersAim = numbersKept || talk.typing ? 1 : 0;
  wake();
}

voice.start({ began: () => talk.wake(), hushed: () => talk.hushed(), blocked: () => notice('Press any key to hear the voice.', 7000) });

/**
 * The person has changed the words to `text`. As long as those that came back stand in it as they were, they keep their
 * meaning. Other words are about what is in view now, and not about what was pointed at then.
 */
function edited(text) {
  if (returned.isIn(text)) return;
  if (returned.any) unpoint();
  returned.forget();
  wake();
}

live.start({
  send,
  problem: text => notice(text, 7000),
  pointed,
  taken: unpoint,
  changed() {
    const button = $('call'), { state } = live;
    button.hidden = !live.there;
    button.classList.toggle('calling', state === 'calling');
    button.classList.toggle('on', state === 'on');
    button.lastElementChild.textContent = { off: '', calling: 'Connecting', on: 'Listening' }[state];
    button.setAttribute('aria-label', state === 'off' ? 'Talk' : 'Stop listening');
    button.setAttribute('aria-pressed', String(state !== 'off'));
    if (state === 'off') talk.ended();
    talk.wake();
  },
});
$('call').addEventListener('click', () => live.toggle());

talk.start({
  changed: look,
  spoken: line => listener.hear(line),
  resized: arrange,
  say(text) {
    const all = returned.again(text, { pointed: pointed(), view: shown });
    const sent = [];
    if (!all.every(words => sent.push(send({ type: 'say', ...words })) && sent.at(-1))) return false;
    returned.forget();
    // The server answers only what reached it.
    return sent.every(how => how === 'here') ? 'here' : true;
  },
  edited,
  /** Escape stops the assistant, or else takes back what was pointed at. */
  escape(busy) {
    if (!busy && [...views.values()].some(view => view.pointed.size)) point({});
    else send({ type: 'stop' });
  },
});

addEventListener('keydown', event => {
  if (event.ctrlKey && event.code === 'Space' && !event.repeat) {
    event.preventDefault();
    if (live.there) live.toggle();
  }
  if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'z' && !talk.typing) {
    event.preventDefault();
    send({ type: event.shiftKey ? 'redo' : 'undo' });
  }
  if (event.key === 'Tab') {
    event.preventDefault();
    if (surfaces.length < 2) return;
    const step = event.shiftKey ? surfaces.length - 1 : 1;
    const at = surfaces.findIndex(s => s.id === shown[0]);
    // Words that came back are about what was in view, together with what they pointed at.
    if (send({ type: 'show', surfaces: [surfaces[(at + step) % surfaces.length].id] })) edited('');
  }
});

home.start({ notice, wait: talk.wait });
addEventListener('resize', arrange);
// Text is laid out for these fonts, so the first picture waits for them.
Promise.all([document.fonts.load('400 16px Figtree'), document.fonts.load('400 16px Newsreader'), document.fonts.load('400 16px "Patrick Hand"')]).finally(connect);
