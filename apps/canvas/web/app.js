// The viewport: keeps the connection, gives every shown surface a frame, and turns pointer and keys into messages.
import { color, css, setTheme } from './palette.js';
import { View, still } from './painter.js';
import { Listener } from './mentions.js';
import { returned } from './returned.js';
import { SpaceView } from './space.js';
import { talk } from './talk.js';
import { voice } from './voice.js';
import { Reporter } from './viewport.js';
import { live } from './live.js';
import { early } from './early.js';
import { asking } from './asking.js';
import { controls } from './controls.js';
import './runtime.js';
import './session-context.js';
import { answer as picture } from './eyes.js';
import { permissions } from './permissions.js';
import { models, summary as modelLine } from './models.js';
import { canvasRows } from './canvas-rows.js';
import { numbers } from './numbers.js';
import { voiceControls } from './voice-controls.js';
import { liveModel } from './live-model.js';
import { mute } from './mute.js';
import { pictures, render } from './export.js';
import * as images from './images.js';
import { LAYER, tools } from './tools.js';
import { moveTool } from './move-tool.js';
import { handleTool } from './handle-tool.js';
import { connectTool } from './connect-tool.js';
import { laser } from './laser.js';
import { heading } from './surface-title.js';
import { sourceAt } from './embed.js';
import { home } from './home.js';
import { groups } from './groups.js';
import { navigation } from './navigation.js';
import { selectionExport } from './selection-export.js';
import { pages } from './page-tile.js';
import { frame } from './frame.js';
import { Lists, first } from './windows.js';

const $ = id => document.getElementById(id);
const canvas = $('canvas'), ctx = canvas.getContext('2d');
const views = new Map();
let shown = [], surfaces = [], doc;
let shade = 0, shadeAim = 0;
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
  socket.onopen = () => { retry = 400; notice(''); sight.forget(); lists.forget(); seen(); };
  // Preparing early (early.js): only a canvas that asks on this connection is told anything.
  socket.addEventListener('open', () => early.hear({}));
  socket.onmessage = ({ data }) => {
    if (data instanceof ArrayBuffer) return voice.play(data);
    const message = JSON.parse(data);
    if (message.type === 'voice') return voice.hear(message);
    if (message.type === 'live') return live.hear(message);
    if (message.type === 'early') return early.hear(message);
    if (message.type === 'render') return void picture(message, send, render, () => document.documentElement.style.colorScheme);
    if (controls.hear(message) || models.hear(message)) return;
    if (message.type === 'stage') update(message);
    if (message.type === 'aim') { views.get(message.surface)?.aimed?.(message); wake(); }
    if (message.type === 'problem') notice(message.text, 7000);
    if (message.type === 'do') DO[message.what]?.(message);
    if (message.type === 'laser') laser.hear(message);
    // Part cover (browser lane): words about pages that were said in this window.
    if (message.type === 'page-word') pages.word(message);
    if (message.type === 'groups') groups.hear(message); // groups (home)
    // The assistant has them now. Words that act by themselves leave them.
    if (message.taken) unpoint();
    // Words come back together with what they pointed at, unless the person is already saying something else.
    if (message.type === 'unsaid') takeBack(message);
    asking.hear(message, send);
    selectionExport.hear(message);
    frame.hear(message);
    permissions.hear(message, send);
    talk.hear(message);
    numbers.hear(message);
  };
  socket.onclose = () => {
    voice.lost();
    live.lost();
    asking.lost();
    permissions.lost();
    notice('The canvas is not running. Reconnecting…');
    setTimeout(connect, retry);
    retry = Math.min(retry * 1.6, 5000);
  };
}

/** Several that come back one after the other are said again together. */
function takeBack({ text, pointed: at, view }) {
  if (!talk.takeBack(text, returned.text)) return;
  asking.returned();
  returned.add({ text, pointed: at, view });
  views.forEach(view => view.pointed.clear());
  for (const { surface, id, part } of returned.pointed) views.get(surface)?.pointAt(id, part);
  live.point(pointed());
  wake();
}

/** What a viewport does by itself when it is told in a word. */
const DO = {
  numbers: ({ at }) => numbers.say('always', at),
  'no-numbers': ({ at }) => numbers.say('off', at),
  fit: () => { shown.forEach(id => views.get(id).fit()); wake(); },
  // The windows of one browser keep the theme in one place, so a copy of the word that comes late changes nothing.
  light: ({ at }) => { if (first(localStorage, 'theme.said', at)) { localStorage.setItem('theme', 'light'); wear('light'); } },
  // Whoever asks for the voice wants to hear it, so the mute of the button goes as well.
  aloud: () => { voice.turn(true); mute.set(false); notice('Voice on', 1500); },
  // "Unmute", said in a live conversation: only the mute of the button goes, and reading aloud stays as it is set.
  hear: () => { if (mute.on) { mute.set(false); notice('Voice on', 1500); } },
  // Whoever says "mute" to the live voice wants it to be quiet, and not to go on listening.
  silent: () => { if (live.state !== 'off') return live.hangUp(); voice.turn(false); notice('Voice off', 1500); },
  // A page that nobody looks at must not open the microphone.
  call: () => { if (document.visibilityState === 'visible') live.call(); },
  'hang-up': () => live.hangUp(),
  dark: ({ at }) => { if (first(localStorage, 'theme.said', at)) { localStorage.setItem('theme', 'dark'); wear('dark'); } },
  home: () => home.show(),
  'no-home': () => home.leave(),
  switcher: () => { if (document.visibilityState === 'visible') navigation.open(); },
  'no-switcher': () => navigation.close(),
  // Words from elsewhere reach every page, and only the one the person looks at opens.
  settings: () => { if (document.visibilityState === 'visible') controls.open(); },
  'no-settings': () => controls.close(),
  ...pictures.words,
  connect: () => tools.activate('connect'),
  'no-connect': () => tools.activate(),
  laser: () => laser.turn(true),
  'no-laser': () => laser.turn(false),
  // A number that the microphone heard, or that came from elsewhere, while a numbered list shows here.
  said: ({ text }) => home.said(text) || navigation.said(text),
};

/** Returns whether there is a connection to send it on, and `'here'` for words that the page carried out itself. */
function send(message) {
  if (socket?.readyState !== WebSocket.OPEN) return false;
  if (message.type === 'say' && (home.said(message.text) || navigation.said(message.text))) return 'here';
  // Which canvas this is about, in case another one is opened before it arrives. An answer to an order names its own.
  socket.send(JSON.stringify({ doc, ...message }));
  return true;
}
/** Words from elsewhere that act on a window act in the one that is in front of the person: this one says when. */
const seen = () => document.visibilityState === 'visible' && send({ type: 'seen' });
addEventListener('focus', seen);
document.addEventListener('visibilitychange', seen);
/** Tells the server what is on the screen, whenever that has come to rest. */
const sight = new Reporter(send);
/** And which numbered list is up, so that a spoken number reaches the window that shows it. */
const lists = new Lists(send, { home, switcher: navigation });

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
    // A drag or dictated words that were under way were for the canvas that is gone, and the words stay to be sent.
    tools.drop();
    laser.forget();
    views.forEach(view => view.close());
    views.clear();
    if (doc !== undefined) { talk.wait(); returned.moved(); }
    // The server has dropped what this page showed of the other canvas, so it is told anew.
    sight.forget();
  }
  doc = message.doc;
  home.stage(message);
  navigation.stage(message);
  shown = message.shown.map(s => s.id);
  surfaces = message.surfaces;
  pictures.see(message, views);
  images.saw(shown);
  const drop = id => { views.get(id)?.close(); views.delete(id); };
  for (const id of views.keys()) if (!shown.includes(id)) drop(id);
  for (const { id, scene, names, module, embeds, handles } of message.shown) {
    // The same name can come back as something else.
    const Kind = scene.space ? SpaceView : View;
    if (views.get(id)?.constructor !== Kind) { drop(id); views.set(id, new Kind(id)); }
    views.get(id).update(scene, now, message.live);
    Object.assign(views.get(id), { names, module, embeds, handles });
  }
  // Browser lane: which things of a surface are page tiles.
  for (const surface of message.shown) views.get(surface.id).pages = surface.pages;
  // A row of a chat is no name: what its part says is the id of a message, which nobody says.
  listener.among(message.shown.flatMap(({ id, module }) => module === 'chat' ? [] : views.get(id).things()));
  $('titles').replaceChildren(...message.shown.map(surface => heading(surface)));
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
    const covered = y + h < innerHeight ? 44 : talk.height();
    view.place(all[i], tools.dragging ? view.floor : Math.min(h / 2, covered));
    view.covered = covered;   // all of it, for what is told of the view
    const title = $('titles').children[i];
    title.style.transform = `translate(${all[i][0]}px, ${all[i][1]}px)`;
    title.classList.toggle('small', shown.length > 1);
    // Beside another surface a heading wraps inside its own frame, so that the kind at its end stays in view.
    title.style.maxWidth = shown.length > 1 ? `${all[i][2]}px` : '';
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
  shade += (shadeAim - shade) * (1 - Math.exp(-elapsed / 70));
  let moving = Math.abs(shadeAim - shade) > 0.01;
  for (const id of shown) moving = views.get(id).draw(ctx, clock, elapsed, { numbers: shade, pixels }) || moving;
  if (shown.length > 1) divide();
  tools.draw(ctx, { pixels });
  moving = laser.draw(ctx, clock) || moving;
  // Browser lane: the pages are drawn in elements over the canvas, which follow their tiles.
  pages.place(shown.map(id => views.get(id)), clock);
  sight.seen(shown.map(id => views.get(id)));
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
const cursor = (name, on) => canvas.classList.toggle(name, on);
/** Makes one edit, like a script does. Resolves to what went wrong, or to nothing. */
const edit = body => fetch('/edit', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) })
  .then(async reply => (reply.ok ? '' : await reply.text()), () => 'The canvas is not running.');
Object.assign(tools, {
  viewAt,
  capture: id => canvas.setPointerCapture(id),
  release: id => canvas.hasPointerCapture(id) && canvas.releasePointerCapture(id),
  settled: () => arrange(),
  wake: () => wake(),
  // The canvas says that a tool is on, so that Escape goes to whatever is open on top.
  changed: () => { tools.special ? canvas.dataset.layer = LAYER : delete canvas.dataset.layer; controls.refresh(); },
});
tools.register('move', handleTool(moveTool({ send, point: held => point(held), cursor, wake }), { send, views: () => shown.map(id => views.get(id)), cursor, wake }));
tools.register('connect', connectTool({ save: edit, say: notice, views: () => shown.map(id => views.get(id)), cursor, wake }));
laser.start({ tools, send, say: notice, wake, cursor, hold: on => talk.gesture(on), still: () => still.matches, view: id => views.get(id) });
// What has no button of its own is a row of the settings. After the tools are there, which the rows ask how they stand.
for (const row of canvasRows({ tools, pictures, laser, home, switcher: navigation.button })) controls.row(row);

// A click does not take the focus from the words, not even for a moment, in which dictated ones would be lost.
canvas.addEventListener('mousedown', event => event.preventDefault());
canvas.addEventListener('pointerdown', event => tools.down(event));
canvas.addEventListener('pointermove', event => tools.move(event));
canvas.addEventListener('pointerup', event => tools.up(event));
canvas.addEventListener('pointercancel', event => tools.cancel(event));
canvas.addEventListener('contextmenu', event => tools.context(event));
// Browser lane: started before the keys below, so that Escape covers a page before it leaves a tool.
pages.start({ host: $('pages'), wake, notice, talk });
// Escape leaves a tool and does nothing else then, unless something is open over the canvas, which it closes first.
addEventListener('keydown', event => {
  const above = () => [...document.querySelectorAll('[data-layer]')].some(open => Number(open.dataset.layer) > LAYER);
  if (event.key !== 'Escape' || !tools.special || above() || !tools.activate()) return;
  event.preventDefault();
  event.stopImmediatePropagation();
}, true);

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
  const view = viewAt(event.clientX, event.clientY), source = sourceAt(view, event.clientX, event.clientY);
  // Part hands (browser lane): on a page tile it opens the page for the hands.
  if (pages.opened(view, event.clientX, event.clientY)) return;
  // On an embed it opens what the embed shows, like Tab would. Anywhere else it brings everything into view.
  if (source) { if (send({ type: 'show', surfaces: [source] })) edited(''); }
  else view?.fit();
  wake();
});

// ---------- pictures ----------
images.start({
  where(x, y) { const view = viewAt(x, y); return view && { surface: view.id, at: view.toSurface(x, y) }; },
  front: () => shown[0],
  notice,
  woke: wake,
});

// ---------- words ----------
/** The numbers show as long as the person is putting something into words, which is when they are needed. */
function look() {
  shadeAim = numbers.shown ? 1 : 0;
  wake();
}
numbers.start({ changed: look, notice, controls, levels: () => live.levels() });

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
    voiceControls.changed();
    // The mute button is there only while something can speak.
    controls.refresh();
    if (live.state === 'off') talk.ended();
    numbers.listen(live.state === 'on');
    talk.wake();
  },
});
liveModel.start({ controls, works: modelLine, later: () => models.later, watch: follow => models.watch(follow) });
voiceControls.start({ controls, live, voice, worker: liveModel, numbers });

// Preparing early (early.js): what is reported about dictated words before they are sent, if the canvas asks for it.
early.start({ send, now: () => ({ pointed: pointed(), view: shown }) });

talk.start({
  armed: (text, fuse) => early.armed(text, fuse),
  snuffed: by => early.snuffed(by),
  changed: () => numbers.typed(talk.typing),
  spoken: line => listener.hear(line),
  resized: arrange,
  say(text) {
    const all = returned.again(text, { pointed: pointed(), view: shown });
    const sent = [], stamp = early.sending(all);
    if (!all.every(words => sent.push(send({ type: 'say', ...words, ...stamp, question: asking.question })) && sent.at(-1))) return false;
    returned.forget();
    asking.words('');
    // The server answers only what reached it.
    if (!sent.every(how => how === 'here')) return true;
    early.kept(stamp);
    return 'here';
  },
  edited(text) {
    if (!text.trim()) early.cleared();
    asking.words(text);
    edited(text);
  },
  /** Escape stops the assistant, or else takes back what was drawn with the laser pointer or pointed at. */
  escape(busy) {
    if (!busy && laser.wipe()) return;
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
  if (event.altKey && event.code === 'KeyL' && !event.repeat) {
    event.preventDefault();
    tools.toggle('connect');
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

mute.start();
groups.start({ notice }); // groups (home): before Home and the switcher, which ask it
// groups (home): `fill(text)` puts words into the empty composer for the person to finish, and says whether it did.
home.start({ notice, wait: talk.wait, fill: text => talk.takeBack(text) });
navigation.start({ notice, wait: talk.wait, left: () => edited(''), open: id => home.open(id), home: () => home.show(), show: id => { if (send({ type: 'show', surfaces: [id] })) edited(''); } });
controls.start({ send, notice, hold: () => talk.hold() });
controls.section(permissions.section);
models.start({ send, notice });
// Every list of this kind says that it is up by its layer, whoever opened it.
new MutationObserver(() => lists.look()).observe(document.body, { subtree: true, attributes: true, attributeFilter: ['data-layer'] });

addEventListener('resize', arrange);
pictures.start({ notice });
selectionExport.start({ send, notice, wake, tools, views: () => views });
controls.row(frame.start({ send, notice, tools, laser }));
// Text is laid out for these fonts, so the first picture waits for them.
Promise.all([document.fonts.load('400 16px Figtree'), document.fonts.load('400 16px Newsreader'), document.fonts.load('400 16px "Patrick Hand"')]).finally(connect);
