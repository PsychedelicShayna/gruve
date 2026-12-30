//! The numbered stream that every part follows, one JSON line each.

use serde::{Deserialize, Serialize};

use crate::{
    AskId, Began, EarState, Event, KeptWhy, Kind, Problem, Report, SegId, SpeechId, Stage, UttId,
    WorkerId,
};

/// The version of the format, the `v` of every line.
pub const VERSION: u8 = 1;

/// An event with its place in the stream.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    pub v: u8,
    pub seq: u64,
    /// Milliseconds on the computer's monotonic clock, which starts anew at every boot.
    pub mono_ms: u64,
    /// The newest microphone sample known when this was published.
    pub audio: u64,
    /// The event that led to this one. An answer to an effect always names the event for which
    /// the machine returned that effect. When an utterance goes on after its ending, this is
    /// how a late answer about the shorter text is told from the current one.
    pub cause: Option<u64>,
    pub event: Event,
}

/// The first line a subscriber sends.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Subscribe {
    pub subscribe: bool,
    /// The last `seq` the subscriber has seen.
    pub after: Option<u64>,
}

/// A line a subscriber receives: a snapshot first and after falling behind, otherwise events.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Line {
    Event(Envelope),
    Snapshot { v: u8, snapshot: Snapshot },
}

/// What a new subscriber needs to draw everything at once.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub seq: u64,
    /// Restore the microphone indicator if a panel opens during a Live call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_audio: Option<crate::LiveIndicator>,
    /// A display joining an active call can pick up its recent text. Empty
    /// for status, ordinary subscribers and all other conversations.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub live_captions: Vec<crate::LiveCaption>,
    pub ear: EarState,
    /// As `until_ms` in the event `ear`.
    pub window_until_ms: Option<u64>,
    /// Those that do not rest yet.
    pub utterances: Vec<OpenUtterance>,
    /// Those that the person can still release.
    pub parked: Vec<ParkedSpeech>,
    pub kept: Vec<KeptOrder>,
    pub held: Option<Report>,
    pub asks: Vec<OpenAsk>,
    pub workers: Vec<RunningWorker>,
    pub run_open: bool,
    pub speaking: Option<Speaking>,
    pub last_bad: Option<Problem>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OpenUtterance {
    pub utt: UttId,
    pub began: Began,
    pub stage: Stage,
    pub segments: Vec<SegmentText>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SegmentText {
    pub seg: SegId,
    /// As in `text.segment`, so that an older text arriving later is recognised.
    pub rev: u32,
    pub text: String,
}

/// Speech that was probably not meant for the assistant.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParkedSpeech {
    pub utt: UttId,
    pub text: String,
}

/// An order that was heard and saved, but not carried out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeptOrder {
    pub utt: UttId,
    pub why: KeptWhy,
    pub text: String,
}

/// A desk step that waits for the person's word.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OpenAsk {
    pub ask: AskId,
    pub what: String,
    pub serious: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunningWorker {
    pub worker: WorkerId,
    pub kind: Kind,
    /// Its latest progress.
    pub line: String,
}

/// What is being read aloud, and how far it has come.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Speaking {
    pub speech: SpeechId,
    /// Counted from 1.
    pub sentence: u16,
    pub of: u16,
}
