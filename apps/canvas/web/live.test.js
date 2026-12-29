// A live conversation with a browser and a server that only pretend to be there.
import { afterEach, beforeEach, expect, test } from 'bun:test';

/** Whether the server lets a window open its microphone, and what it does then. */
let free = true, going;
let allowed, tracks, peers, sent, problems, connected, audios, pointed, taken, late = [];
const wait = () => new Promise(resolve => setImmediate(resolve));
const stream = () => {
  const track = { stopped: false, stop() { this.stopped = true; } };
  tracks.push(track);
  return { getTracks: () => [track] };
};
class Peer {
  connectionState = 'new';
  constructor() { peers.push(this); }
  addTrack() {}
  createDataChannel(name) { this.channel = name; }
  createOffer() { return Promise.resolve({ type: 'offer', sdp: 'mine' }); }
  setLocalDescription(offer) { this.localDescription = offer; return Promise.resolve(); }
  setRemoteDescription(answer) { this.answer = answer; return answer.sdp === 'nonsense' ? Promise.reject(new Error('no such thing')) : Promise.resolve(); }
  close() { this.connectionState = 'closed'; }
  becomes(state) { this.connectionState = state; this.onconnectionstatechange(); }
}
const meter = { fftSize: 4, connect() {}, disconnect() {}, getFloatTimeDomainData: samples => samples.fill(0.1) };
Object.defineProperty(navigator, 'mediaDevices', { value: { getUserMedia: () => allowed() }, configurable: true });
const before = { AudioContext: globalThis.AudioContext, addEventListener: globalThis.addEventListener, setTimeout: globalThis.setTimeout, clearTimeout: globalThis.clearTimeout };
const pretend = {
  RTCPeerConnection: Peer,
  AudioContext: class { resume() {} createAnalyser() { return { ...meter }; } createMediaStreamSource() { return { ...meter }; } },
  Audio: class { muted = false; constructor() { audios.push(this); } play() { return Promise.resolve(); } },
  addEventListener() {},
  setTimeout: act => late.push(act),
  clearTimeout: id => { late[id - 1] = () => {}; },
};

const { live } = await import('./live.js');

beforeEach(() => {
  // The other tests in this process have their own browser.
  Object.assign(globalThis, pretend);
  live.over();
  [free, going] = [true, undefined];
  [allowed, tracks, peers, sent, problems, connected, audios] = [async () => stream(), [], [], [], [], true, []];
  [pointed, taken, late] = [[], 0, []];
  live.there = true;
  live.start({ changed() {}, pointed: () => pointed, taken: () => { taken++; pointed = []; }, send: message => {
    if (!connected) return false;
    if (message.type !== 'ring') sent.push(message);
    else if (free) going = live.hear({ is: 'go', call: message.call });
    else live.hear({ is: 'over', call: message.call, problem: 'You are already talking in another window.' });
    return true;
  }, problem: text => problems.push(text) });
});
afterEach(() => { live.over(); Object.assign(globalThis, before); });

/** Calls, and waits until the microphone is open and the call is made. */
const calls = () => { live.call(); return going; };

/** The server answers the last call. */
const hear = message => live.hear({ call: sent.findLast(({ type }) => type === 'call').call, ...message });

async function talking() {
  await calls();
  hear({ is: 'answer', sdp: 'theirs' });
  peers.at(-1).becomes('connected');
  peers.at(-1).ontrack({ streams: [{}] });
}

test('a call connects the microphone with the voice, and hanging up lets go of it', async () => {
  const call = calls();
  expect(live.state).toBe('calling');
  await call;
  expect(sent).toEqual([{ type: 'call', call: expect.any(Number), offer: 'mine', pointed: [] }]);
  expect(peers[0].channel).toBe('oai-events');
  hear({ is: 'answer', sdp: 'theirs' });
  expect(peers[0].answer).toEqual({ type: 'answer', sdp: 'theirs' });
  peers[0].becomes('connected');
  expect(live.state).toBe('on');
  live.toggle();
  expect(live.state).toBe('off');
  expect(sent.at(-1)).toEqual({ type: 'hangup', call: sent[0].call });
  expect(tracks[0].stopped).toBe(true);
  expect(peers[0].connectionState).toBe('closed');
});

test('a call that was given up while the browser asked opens no microphone', async () => {
  let allow;
  allowed = () => new Promise(resolve => { allow = resolve; });
  const call = calls();
  live.toggle();
  allow(stream());
  await call;
  expect(live.state).toBe('off');
  expect(tracks[0].stopped).toBe(true);
  expect(peers).toEqual([]);
});

test('whatever goes wrong, the microphone is closed and the person is told', async () => {
  allowed = () => Promise.reject(Object.assign(new Error('no'), { name: 'NotAllowedError' }));
  await calls();
  expect(problems.pop()).toContain('does not let');
  allowed = async () => stream();

  connected = false;
  await calls();
  expect(problems.pop()).toContain('not running');
  connected = true;

  await calls();
  hear({ is: 'answer', sdp: 'nonsense' });
  await wait();
  expect(problems.pop()).toContain('no such thing');

  await talking();
  peers.at(-1).becomes('failed');
  expect(problems.pop()).toContain('cut off');

  await talking();
  hear({ is: 'over', problem: 'The live voice ended.' });
  expect(problems.pop()).toBe('The live voice ended.');
  expect(live.state).toBe('off');
  // Without a connection none was opened.
  expect(tracks).toHaveLength(3);
  expect(tracks.every(track => track.stopped)).toBe(true);

  // What an old connection still reports is nobody's problem.
  await talking();
  peers.at(-2).becomes('failed');
  expect([live.state, problems]).toEqual(['on', []]);
});

test('after "stop" the voice is silent until it says something new', async () => {
  await talking();
  live.says('live-1-2');
  hear({ is: 'quiet' });
  expect(audios.at(-1).muted).toBe(true);
  expect(live.levels().voice).toBe(0);
  live.says('live-1-2');
  expect(audios.at(-1).muted).toBe(true);
  live.says('live-1-4');
  expect(audios.at(-1).muted).toBe(false);
  expect(live.levels().voice).toBeGreaterThan(0);
});

test('a muted voice stays silent through new lines and new calls, and the call and the microphone stay', async () => {
  live.mute(true);
  await talking();
  expect([audios.at(-1).muted, live.state, tracks.at(-1).stopped]).toEqual([true, 'on', false]);
  // After "stop" the next line would be heard again.
  live.says('live-1-2');
  hear({ is: 'quiet' });
  live.says('live-1-4');
  expect(audios.at(-1).muted).toBe(true);
  // The voice is still seen to speak.
  expect(live.levels().voice).toBeGreaterThan(0);
  expect(sent.filter(({ type }) => type !== 'call')).toEqual([]);

  live.hangUp();
  await talking();
  expect(audios.at(-1).muted).toBe(true);
  live.mute(false);
  expect([audios.at(-1).muted, live.state]).toEqual([false, 'on']);

  // Unmuting does not bring back what "stop" has silenced.
  live.says('live-2-2');
  hear({ is: 'quiet' });
  live.mute(true);
  live.mute(false);
  expect(audios.at(-1).muted).toBe(true);
  live.says('live-2-4');
  expect(audios.at(-1).muted).toBe(false);
});

test('without an assistant no microphone opens, however it is asked for', async () => {
  live.lost();
  await calls();
  expect([live.state, tracks.length, sent]).toEqual(['off', 0, []]);
  expect(problems).toHaveLength(1);
  // The next server may have none either.
  live.hear({ is: 'there' });
  await talking();
  live.lost();
  expect([live.there, live.state, tracks[0].stopped]).toEqual([false, 'off', true]);
});

test('the server hears that a call is over only when its microphone is closed', async () => {
  await talking();
  const open = [], { call } = sent[0];
  live.start({ changed() {}, pointed: () => [], taken() {}, send: message => { open.push([message, tracks[0].stopped]); return true; }, problem() {} });
  // Also if it was the server that ended it, because then another window waits for this one.
  live.hear({ is: 'over', call, problem: null });
  expect(open).toEqual([[{ type: 'hangup', call }, true]]);
});

test('the microphone stays closed while another window has one', async () => {
  free = false;
  await calls();
  expect([live.state, tracks, problems]).toEqual(['off', [], ['You are already talking in another window.']]);
  free = true;
  await talking();
  expect([live.state, tracks.length]).toEqual(['on', 1]);
});

test('an assistant that takes too long to say whether they may talk is given up', () => {
  live.start({ changed() {}, pointed: () => [], taken() {}, send: message => sent.push(message), problem: text => problems.push(text) });
  live.call();
  expect([live.state, tracks]).toEqual(['calling', []]);
  late.forEach(act => act());
  expect([live.state, sent.at(-1).type]).toEqual(['off', 'hangup']);
  expect(problems.pop()).toContain('did not answer');
});

test('a call that nobody answers ends by itself', async () => {
  await calls();
  late.forEach(act => act());
  expect([live.state, tracks[0].stopped, sent.at(-1).type]).toEqual(['off', true, 'hangup']);
  expect(problems.pop()).toContain('did not answer');
  await talking();
  late.forEach(act => act());
  expect(live.state).toBe('on');
});

test('news about an earlier call does not touch the new one', async () => {
  await talking();
  const { call } = sent[0];
  live.toggle();
  await calls();
  pointed = [{ surface: 's', id: 'a' }];
  for (const is of ['over', 'answer', 'taken', 'quiet']) live.hear({ is, call, sdp: 'old', problem: null });
  expect([live.state, tracks[1].stopped, peers[1].answer, taken]).toEqual(['calling', false, undefined, 0]);
  hear({ is: 'answer', sdp: 'new' });
  expect(peers[1].answer.sdp).toBe('new');
});

test('the server always knows what is pointed at', async () => {
  const [a, b] = ['a', 'b'].map(id => [{ surface: 's', id }]);
  pointed = a;
  const call = calls();
  // Before the call is made nobody would remember it, so it goes along with the call.
  live.point(pointed);
  await call;
  expect(sent).toEqual([{ type: 'call', call: expect.any(Number), offer: 'mine', pointed: a }]);
  live.point(a);
  live.point(b);
  live.point(b);
  expect(sent.slice(1)).toEqual([{ type: 'point', pointed: b }]);
  // The server has forgotten what it passed on, and the same thing can be meant again.
  hear({ is: 'taken' });
  live.point(pointed);
  expect([taken, sent.length]).toEqual([1, 2]);
  live.point(b);
  // Typed words take it along as well, and then it is gone from the page.
  live.point([]);
  expect(sent.slice(2)).toEqual([{ type: 'point', pointed: b }, { type: 'point', pointed: [] }]);
});
