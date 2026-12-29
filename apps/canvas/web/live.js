// A live conversation: the microphone goes straight to a voice that hears the person all the time, and that voice comes
// back the same way. The server only passes on the first handshake, and later the words.
let peer = null, microphone = null, sound = null, context, ears = null, mouth = null;
/** Attempts to talk, so that one that was given up while it waited for permission does nothing any more. */
let attempt = 0;
/** The voice is silent until it says something other than this. `null` while it can be heard. */
let hushed = null, line = '';
/** The person does not want to hear the voice in this window, in this call or the next. The microphone stays as it is. */
let muted = false;
/** The server knows of this call, and what is pointed at in it. */
let offered = false, told = '', patience = 0;
/** In milliseconds. The assistant may still have to start. */
const LONGEST = 60000;
let handlers = { changed() {}, send: () => false, problem() {}, pointed: () => [], taken() {} };

export const live = {
  /** `off`, `calling` or `on`. The microphone is closed whenever it is off. */
  state: 'off',
  /** The server has an assistant, so there may be a live voice. */
  there: false,

  /**
   * `changed()` when the state did, `send(message)`, which returns whether it is on its way, `problem(text)`, `pointed()`
   * for what the person points at, and `taken()` when the assistant has been told that.
   */
  start(given) { handlers = given; },

  toggle() {
    if (this.state === 'off') return this.call();
    this.hangUp();
  },

  /** Asks for a conversation. The microphone opens when the server says that no other window has one. */
  call() {
    if (this.state !== 'off') return;
    // Otherwise the microphone would be open for nobody.
    if (!this.there) return handlers.problem('There is no assistant that could listen.');
    const mine = ++attempt;
    become('calling');
    if (!handlers.send({ type: 'ring', call: mine })) return this.lose('The canvas is not running.');
    this.wait('The assistant did not answer.');
  },

  /** Gives up unless something happens in time. */
  wait(problem) {
    const mine = attempt;
    clearTimeout(patience);
    patience = setTimeout(() => { if (mine === attempt && this.state === 'calling') this.lose(problem); }, LONGEST);
  },

  async open() {
    const mine = attempt;
    // How long the person takes to allow it is up to them.
    clearTimeout(patience);
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true } });
      // Meanwhile the person may have changed their mind.
      if (mine !== attempt) return silence(stream);
      microphone = stream;
      peer = new RTCPeerConnection();
      const own = peer;
      for (const track of stream.getTracks()) {
        peer.addTrack(track, stream);
        track.onended = () => { if (mine === attempt) this.lose('The microphone is gone.'); };
      }
      // The other end expects it, but what is said arrives through the server.
      peer.createDataChannel('oai-events');
      peer.ontrack = ({ streams, track }) => hearVoice(streams[0] ?? new MediaStream([track]));
      peer.onconnectionstatechange = () => {
        if (own !== peer) return;
        if (own.connectionState === 'connected') become('on');
        if (['failed', 'closed'].includes(own.connectionState)) this.lose('The live voice was cut off.');
      };
      context ??= new AudioContext();
      context.resume();
      ears = meter(stream);
      await peer.setLocalDescription(await peer.createOffer());
      if (mine !== attempt) return;
      const pointed = handlers.pointed();
      if (!handlers.send({ type: 'call', call: mine, offer: peer.localDescription.sdp, pointed })) return this.lose('The canvas is not running.');
      [offered, told] = [true, JSON.stringify(pointed)];
      this.wait('The live voice did not answer.');
    } catch (error) {
      if (mine === attempt) this.lose(error.name === 'NotAllowedError' ? 'The browser does not let the canvas use the microphone.' : `The microphone cannot be used: ${error.message}`);
    }
  },

  hangUp() {
    if (this.state === 'off') return;
    // First the microphone, because then another window may open its own.
    const call = attempt;
    this.over();
    handlers.send({ type: 'hangup', call });
  },

  /** It ended without the person wanting it. */
  lose(problem) {
    this.hangUp();
    handlers.problem(problem);
  },

  /** The server is gone, and perhaps the next one has no assistant. */
  lost() {
    this.there = false;
    this.over();
    handlers.changed();
  },

  /** Nobody sends the words of a live conversation, so the server has to know at any time what "this" is. */
  point(pointed) {
    if (!offered) return;
    const now = JSON.stringify(pointed);
    if (now !== told && handlers.send({ type: 'point', pointed })) told = now;
  },

  /** Lets go of the microphone and everything else. */
  over() {
    attempt++;
    offered = false;
    clearTimeout(patience);
    if (microphone) silence(microphone);
    for (const end of [ears, mouth]) end?.from.disconnect();
    const old = peer;
    if (sound) sound.srcObject = null;
    [peer, microphone, sound, ears, mouth, hushed, line] = [null, null, null, null, null, null, ''];
    old?.close();
    become('off');
  },

  hear({ is, call, sdp, problem }) {
    if (is === 'there') { this.there = true; handlers.changed(); }
    // What still comes from an earlier call says nothing about this one.
    if (this.state === 'off' || call !== attempt) return;
    if (is === 'go' && !microphone) return this.open();
    if (is === 'taken') {
      told = '[]';
      handlers.taken();
    }
    if (is === 'answer') {
      const mine = attempt;
      peer?.setRemoteDescription({ type: 'answer', sdp }).catch(error => { if (mine === attempt) this.lose(`The live voice could not be reached: ${error.message}`); });
    }
    if (is === 'quiet') this.quiet();
    if (is === 'over') {
      this.hangUp();
      if (problem) handlers.problem(problem);
    }
  },

  /** What the voice was saying is not wanted any more. The next thing it says is. */
  quiet() {
    if (!sound) return;
    hushed = line;
    sound.muted = true;
  },

  get muted() {
    return muted;
  },

  /** Only what is heard: the call goes on, and the voice still hears the person. */
  mute(on) {
    muted = on;
    if (sound) sound.muted = muted || hushed !== null;
  },

  /** The voice is saying something in this line. */
  says(id) {
    line = id;
    if (hushed === null || hushed === id) return;
    hushed = null;
    if (sound) sound.muted = muted;
  },

  /** How loud the person and the voice are right now, from 0 to 1. */
  levels() {
    return { person: loudness(ears), voice: hushed === null ? loudness(mouth) : 0 };
  },
};

function become(state) {
  if (live.state === state) return;
  live.state = state;
  handlers.changed();
}

function silence(stream) {
  for (const track of stream.getTracks()) { track.onended = null; track.stop(); }
}

function hearVoice(stream) {
  sound = new Audio();
  sound.srcObject = stream;
  sound.muted = muted || hushed !== null;
  sound.play().catch(() => handlers.problem('Press any key to hear the voice.'));
  addEventListener('keydown', () => sound?.play().catch(() => {}), { once: true });
  mouth = meter(stream);
}

/** Listens to a stream without letting it be heard. */
function meter(stream) {
  const from = context.createMediaStreamSource(stream);
  const to = Object.assign(context.createAnalyser(), { fftSize: 512, smoothingTimeConstant: 0.2 });
  from.connect(to);
  return { from, to, samples: new Float32Array(to.fftSize) };
}

function loudness(end) {
  if (!end) return 0;
  end.to.getFloatTimeDomainData(end.samples);
  return Math.min(1, Math.sqrt(end.samples.reduce((sum, v) => sum + v * v, 0) / end.samples.length) * 5);
}
