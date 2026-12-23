// A live conversation with a browser and a server that only pretend to be there.
import { afterEach, beforeEach, expect, test } from 'bun:test';

let allowed, tracks, peers, sent, problems, connected, audios;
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
const before = { AudioContext: globalThis.AudioContext, addEventListener: globalThis.addEventListener };
const pretend = {
  RTCPeerConnection: Peer,
  AudioContext: class { resume() {} createAnalyser() { return { ...meter }; } createMediaStreamSource() { return { ...meter }; } },
  Audio: class { muted = false; constructor() { audios.push(this); } play() { return Promise.resolve(); } },
  addEventListener() {},
};

const { live } = await import('./live.js');

beforeEach(() => {
  // The other tests in this process have their own browser.
  Object.assign(globalThis, pretend);
  live.over();
  [allowed, tracks, peers, sent, problems, connected, audios] = [async () => stream(), [], [], [], [], true, []];
  live.start({ changed() {}, send: message => { if (connected) sent.push(message); return connected; }, problem: text => problems.push(text) });
});
afterEach(() => { live.over(); Object.assign(globalThis, before); });

async function talking() {
  await live.call();
  live.hear({ is: 'answer', sdp: 'theirs' });
  peers.at(-1).becomes('connected');
  peers.at(-1).ontrack({ streams: [{}] });
}

test('a call connects the microphone with the voice, and hanging up lets go of it', async () => {
  const call = live.call();
  expect(live.state).toBe('calling');
  await call;
  expect(sent).toEqual([{ type: 'call', offer: 'mine' }]);
  expect(peers[0].channel).toBe('oai-events');
  live.hear({ is: 'answer', sdp: 'theirs' });
  expect(peers[0].answer).toEqual({ type: 'answer', sdp: 'theirs' });
  peers[0].becomes('connected');
  expect(live.state).toBe('on');
  live.toggle();
  expect(live.state).toBe('off');
  expect(sent.at(-1)).toEqual({ type: 'hangup' });
  expect(tracks[0].stopped).toBe(true);
  expect(peers[0].connectionState).toBe('closed');
});

test('a call that was given up while the browser asked opens no microphone', async () => {
  let allow;
  allowed = () => new Promise(resolve => { allow = resolve; });
  const call = live.call();
  live.toggle();
  allow(stream());
  await call;
  expect(live.state).toBe('off');
  expect(tracks[0].stopped).toBe(true);
  expect(peers).toEqual([]);
});

test('whatever goes wrong, the microphone is closed and the person is told', async () => {
  allowed = () => Promise.reject(Object.assign(new Error('no'), { name: 'NotAllowedError' }));
  await live.call();
  expect(problems.pop()).toContain('does not let');
  allowed = async () => stream();

  connected = false;
  await live.call();
  expect(problems.pop()).toContain('not running');
  connected = true;

  await live.call();
  live.hear({ is: 'answer', sdp: 'nonsense' });
  await wait();
  expect(problems.pop()).toContain('no such thing');

  await talking();
  peers.at(-1).becomes('failed');
  expect(problems.pop()).toContain('cut off');

  await talking();
  live.hear({ is: 'over', problem: 'The live voice ended.' });
  expect(problems.pop()).toBe('The live voice ended.');
  expect(live.state).toBe('off');
  expect(tracks).toHaveLength(4);
  expect(tracks.every(track => track.stopped)).toBe(true);

  // What an old connection still reports is nobody's problem.
  await talking();
  peers.at(-2).becomes('failed');
  expect([live.state, problems]).toEqual(['on', []]);
});

test('after "stop" the voice is silent until it says something new', async () => {
  await talking();
  live.says('live-1-2');
  live.hear({ is: 'quiet' });
  expect(audios.at(-1).muted).toBe(true);
  expect(live.levels().voice).toBe(0);
  live.says('live-1-2');
  expect(audios.at(-1).muted).toBe(true);
  live.says('live-1-4');
  expect(audios.at(-1).muted).toBe(false);
  expect(live.levels().voice).toBeGreaterThan(0);
});
