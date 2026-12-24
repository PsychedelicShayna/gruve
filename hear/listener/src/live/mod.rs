//! `gruve-listen live`: publishes when somebody speaks and what they said, as events.
//!
//! One thread reads the source, one detects speech, one recognises it. Another program can open and
//! close the microphone over a control connection.

mod control;
mod publisher;
mod recogniser;
mod recording;
mod speech_detector;
#[cfg(test)]
mod tests;

use std::{
    collections::VecDeque,
    io,
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail};
use gruve_events::{Event, Problem, SegId};
use gruve_parakeet::Parakeet;

use self::{
    control::Switch,
    publisher::Publisher,
    recogniser::{Piece, Speech, Work},
    recording::Recording,
    speech_detector::{Heard, SpeechDetector},
};
use crate::{
    cli::LiveArgs,
    config::{CaptureConfig, Config},
    signals::SignalsState,
    source::{self, Chunk, Source},
};

/// A microphone that delivers nothing for this long counts as lost.
const LONGEST_GAP: Duration = Duration::from_secs(2);
/// A recorder that was ended has this long to go. If the driver holds on to it, it never does.
const LONGEST_ENDING: Duration = Duration::from_secs(5);
const SIGNAL_CHECK: Duration = Duration::from_millis(250);

/// Silence that Parakeet hears before each speech, 0.3 s. Without it, it takes more coughs and
/// breaths for "yeah".
const LEAD_IN: usize = 4_800;

enum Input {
    Audio(Chunk),
    SourceEnded,
    Turn(Switch, Sender<Result<()>>),
    Recognise(Piece),
}

/// The recording that is running, if the microphone is open.
type CurrentRecording = Arc<Mutex<Option<Arc<Recording>>>>;

/// Opens the source. The signals are its own: stopping them ends only this recording.
type OpenSource = Box<dyn FnMut(&SignalsState) -> Result<Source>>;

#[derive(Clone, Copy, PartialEq)]
enum Flow {
    NotYet,
    Arriving,
    Lost,
}

struct OpenMicrophone {
    recording: Arc<Recording>,
    signals: SignalsState,
    flow: Flow,
    last_audio: Instant,
}

struct Listener {
    /// The name of the source in `mic.up`.
    source_name: String,
    open_source: OpenSource,
    inputs: Receiver<Input>,
    sender: Sender<Input>,
    /// Requests that came while the microphone was closing.
    postponed: VecDeque<Input>,
    signals: SignalsState,
    detector: SpeechDetector,
    recogniser: SyncSender<Work>,
    publisher: Arc<Publisher>,
    current: CurrentRecording,
    microphone: Option<OpenMicrophone>,
    next_sample: u64,
    /// The latest speech, and the number of its `speech.start`.
    seg: SegId,
    started_by: u64,
}

impl Listener {
    fn new(
        source_name: String,
        open_source: OpenSource,
        signals: SignalsState,
        detector: SpeechDetector,
        recogniser: SyncSender<Work>,
        publisher: Arc<Publisher>,
    ) -> Self {
        let (sender, inputs) = mpsc::channel();
        Self {
            source_name,
            open_source,
            inputs,
            sender,
            postponed: VecDeque::new(),
            signals,
            detector,
            recogniser,
            publisher,
            current: CurrentRecording::default(),
            microphone: None,
            next_sample: 0,
            seg: SegId(0),
            started_by: 0,
        }
    }

    /// Returns when asked to stop, or with `ends_with_source` once the source has ended. However
    /// it ends, the microphone is closed.
    fn run(&mut self, ends_with_source: bool) -> Result<()> {
        let result = self
            .follow_inputs(ends_with_source)
            .and_then(|()| self.close_microphone());
        self.abandon_recording();
        result
    }

    fn follow_inputs(&mut self, ends_with_source: bool) -> Result<()> {
        while !self.signals.should_stop() {
            match self.next_input() {
                Some(Input::Audio(chunk)) => self.hear(chunk)?,
                Some(Input::SourceEnded) => {
                    let known = self.flow() == Some(Flow::Lost);
                    self.finish_recording()?;
                    if !known {
                        self.publish_loss()?;
                    }
                    if ends_with_source {
                        return Ok(());
                    }
                }
                Some(Input::Turn(Switch::Open, done)) => {
                    // One that is lost is started again.
                    if self.flow() == Some(Flow::Lost) {
                        self.close_microphone()?;
                        // Not for a reader that left meanwhile.
                        self.publisher.check()?;
                    }
                    let opened = self.open_microphone();
                    if opened.is_err() {
                        self.publish_loss()?;
                    }
                    let _ = done.send(opened);
                }
                Some(Input::Turn(Switch::Close, done)) => {
                    self.close_microphone()?;
                    let _ = done.send(Ok(()));
                }
                Some(Input::Recognise(piece)) => self.pass_on(piece)?,
                None => {}
            }
            self.check_for_gap()?;
            self.publisher.check()?;
        }
        Ok(())
    }

    fn pass_on(&self, piece: Piece) -> Result<()> {
        match self.recogniser.try_send(Work::Piece(piece)) {
            Err(TrySendError::Full(Work::Piece(Piece { answer, .. }))) => {
                let _ = answer.send(Err(anyhow!("the recogniser is too far behind")));
                Ok(())
            }
            sent => sent.map_err(|_| anyhow!("the recogniser has stopped")),
        }
    }

    fn next_input(&mut self) -> Option<Input> {
        if let Some(input) = self.postponed.pop_front() {
            return Some(input);
        }
        match self.inputs.recv_timeout(SIGNAL_CHECK) {
            Ok(input) => Some(input),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => unreachable!("the listener holds a sender"),
        }
    }

    fn open_microphone(&mut self) -> Result<()> {
        if self.microphone.is_some() {
            return Ok(());
        }
        let signals = SignalsState::default();
        let source = (self.open_source)(&signals)?;
        let inputs = self.sender.clone();
        thread::Builder::new()
            .name("read-source".into())
            .spawn(move || {
                for chunk in source {
                    if inputs.send(Input::Audio(chunk)).is_err() {
                        return;
                    }
                }
                let _ = inputs.send(Input::SourceEnded);
            })?;
        let recording = Arc::new(Recording::starting_at(self.next_sample));
        self.set_current(Some(Arc::clone(&recording)));
        self.microphone = Some(OpenMicrophone {
            recording,
            signals,
            flow: Flow::NotYet,
            last_audio: Instant::now(),
        });
        Ok(())
    }

    /// Everything recorded until now is still heard. A recorder that does not end is an error, and
    /// ends the listener: nobody could tell its late sound from that of the next recorder.
    fn close_microphone(&mut self) -> Result<()> {
        let Some(microphone) = &self.microphone else {
            return Ok(());
        };
        microphone.signals.stop();
        let mut last_sign = Instant::now();
        loop {
            let left = LONGEST_ENDING.saturating_sub(last_sign.elapsed());
            let input = self.inputs.recv_timeout(left);
            match input.context("the recorder does not end")? {
                Input::Audio(chunk) => {
                    last_sign = Instant::now();
                    self.hear(chunk)?;
                }
                Input::SourceEnded => return self.finish_recording(),
                request => self.postponed.push_back(request),
            }
        }
    }

    /// Ends a recording that an error has left running. Nothing more of it is published.
    fn abandon_recording(&mut self) {
        let Some(microphone) = self.microphone.take() else {
            return;
        };
        self.set_current(None);
        microphone.recording.end();
        microphone.signals.stop();
        let given_up = Instant::now() + LONGEST_GAP;
        let left = || given_up.saturating_duration_since(Instant::now());
        while let Ok(input) = self.inputs.recv_timeout(left()) {
            if matches!(input, Input::SourceEnded) {
                break;
            }
        }
    }

    fn finish_recording(&mut self) -> Result<()> {
        self.cut_speech()?;
        self.set_current(None);
        if let Some(microphone) = self.microphone.take() {
            microphone.recording.end();
        }
        Ok(())
    }

    fn flow(&self) -> Option<Flow> {
        self.microphone.as_ref().map(|microphone| microphone.flow)
    }

    fn set_current(&self, recording: Option<Arc<Recording>>) {
        *self.current.lock().unwrap_or_else(|e| e.into_inner()) = recording;
    }

    fn check_for_gap(&mut self) -> Result<()> {
        let Some(microphone) = &mut self.microphone else {
            return Ok(());
        };
        if microphone.flow == Flow::Lost || microphone.last_audio.elapsed() < LONGEST_GAP {
            return Ok(());
        }
        microphone.flow = Flow::Lost;
        self.cut_speech()?;
        self.publish_loss()
    }

    fn publish_loss(&self) -> Result<()> {
        let why = Problem::NoMicrophone;
        self.publisher.publish(Event::MicDown { why }, None)?;
        Ok(())
    }

    fn hear(&mut self, chunk: Chunk) -> Result<()> {
        let Some(microphone) = &mut self.microphone else {
            return Ok(());
        };
        // Silence, so that positions still tell the time.
        let pcm = if chunk.muted {
            vec![0; chunk.pcm.len()]
        } else {
            chunk.pcm
        };
        microphone.last_audio = Instant::now();
        self.next_sample = microphone.recording.push(&pcm);
        self.publisher.set_newest_sample(self.next_sample);
        // What a stalled recorder still held when it was closed does not bring it back.
        let is_leftover = microphone.flow == Flow::Lost && microphone.signals.should_stop();
        if microphone.flow != Flow::Arriving && !is_leftover {
            microphone.flow = Flow::Arriving;
            let source = self.source_name.clone();
            self.publisher.publish(Event::MicUp { source }, None)?;
        }
        for heard in self.detector.hear(&pcm)? {
            self.publish_heard(heard)?;
        }
        Ok(())
    }

    fn cut_speech(&mut self) -> Result<()> {
        match self.detector.stop(self.next_sample) {
            Some(end) => self.publish_heard(end),
            None => Ok(()),
        }
    }

    fn publish_heard(&mut self, heard: Heard) -> Result<()> {
        let Some(microphone) = &self.microphone else {
            return Ok(());
        };
        match heard {
            Heard::Start { from } => {
                self.seg.0 += 1;
                microphone.recording.speech_started(from);
                let start = Event::SpeechStart {
                    seg: self.seg,
                    sample: from,
                };
                self.started_by = self.publisher.publish(start, None)?;
            }
            Heard::Level { sample, prob } => {
                let level = Event::SpeechLevel {
                    seg: self.seg,
                    sample,
                    prob,
                };
                self.publisher.publish(level, Some(self.started_by))?;
            }
            Heard::End {
                from,
                to,
                heard_until,
            } => {
                let pcm = microphone.recording.speech_ended(to, heard_until);
                let end = Event::SpeechEnd {
                    seg: self.seg,
                    from,
                    to,
                };
                let ended_by = self.publisher.publish(end, Some(self.started_by))?;
                let speech = Speech {
                    seg: self.seg,
                    pcm,
                    ended_by,
                };
                match self.recogniser.try_send(Work::Speech(speech)) {
                    Ok(()) => {}
                    // It is too far behind. Listening goes on, and the gap is told.
                    Err(TrySendError::Full(_)) => {
                        let problem = Problem::Recognition;
                        let failed = Event::TextFailed {
                            seg: self.seg,
                            problem,
                        };
                        self.publisher.publish(failed, Some(ended_by))?;
                    }
                    Err(TrySendError::Disconnected(_)) => bail!("the recogniser has stopped"),
                }
            }
        }
        Ok(())
    }
}

/// Sound without words gives an empty text. The classifier of the other mode is left out: it threw
/// away a short "no", and let most coughs through that Parakeet takes for a word.
fn load_recogniser(
    config: &Config,
) -> Result<impl FnMut(&[i16]) -> Result<String> + Send + 'static> {
    let mut parakeet = Parakeet::start_loading(&config.resolve_models_dir(), &config.asr)?;
    Ok(move |pcm: &[i16]| {
        let with_lead_in = [&[0; LEAD_IN], pcm].concat();
        Ok(parakeet.transcribe(&with_lead_in)?.trim().to_string())
    })
}

/// Whether the program at the other end of a pipe or socket is gone. Writing shows that too, but in a
/// quiet room there may be nothing to write for a long time.
fn is_gone(ours: &impl AsRawFd) -> bool {
    let mut state = libc::pollfd {
        fd: ours.as_raw_fd(),
        events: 0,
        revents: 0,
    };
    // SAFETY: `state` is one valid pollfd, and with 0 ms this does not wait.
    unsafe { libc::poll(&mut state, 1, 0) };
    state.revents & (libc::POLLERR | libc::POLLHUP) != 0
}

pub fn run(args: LiveArgs) -> Result<()> {
    if args.source == "stdin" {
        bail!("live mode needs a source that keeps time: mic or file:PATH");
    }
    let config = Config::load(args.config.as_deref())?.with_models_dir(args.models_dir);
    // The models and all positions need 16 kHz, whatever the settings of the other mode are.
    let capture = CaptureConfig {
        device: config.capture.device.clone(),
        ..CaptureConfig::default()
    };
    let source_name = if args.source == "mic" {
        capture.device.clone()
    } else {
        args.source.clone()
    };
    let (publisher, writing) = Publisher::start(io::stdout(), || is_gone(&io::stdout()))?;
    let signals = SignalsState::install()?;
    let muting = signals.clone();
    let detector_folder = config.resolve_models_dir().join("vad");
    let detector = SpeechDetector::load_from(&detector_folder)?;
    let (recogniser, recognising) =
        recogniser::start(Arc::clone(&publisher), load_recogniser(&config)?)?;
    let open_source = Box::new(move |own_signals: &SignalsState| {
        let source = source::open(&args.source, &capture, &own_signals.muted_with(&muting))?;
        Ok(if args.source.starts_with("file:") {
            source::at_speaking_pace(source, capture.sample_rate)
        } else {
            source
        })
    });
    let mut listener = Listener::new(
        source_name,
        open_source,
        signals,
        detector,
        recogniser,
        publisher,
    );

    let result = serve_and_listen(&mut listener, args.control.as_deref(), detector_folder);
    // What was said last still gets its text. Parakeet must not be left loading either.
    drop(listener);
    let recognised = recognising.join();
    let written = writing.finish();
    result?;
    recognised.map_err(|_| anyhow!("the recogniser crashed"))?;
    written
}

fn serve_and_listen(
    listener: &mut Listener,
    control: Option<&Path>,
    detector_folder: PathBuf,
) -> Result<()> {
    match control {
        Some(socket) => control::serve(
            socket,
            listener.sender.clone(),
            Arc::clone(&listener.current),
            detector_folder,
        )?,
        None => listener.open_microphone()?,
    }
    // Without a control connection nobody could open the microphone again.
    listener.run(control.is_none())
}
