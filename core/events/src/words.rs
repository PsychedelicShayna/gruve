//! The vocabulary: small choices that events and effects are made of.

use serde::{Deserialize, Serialize};

use crate::{PromptId, SegId, SpeechId, UttId};

/// A wake phrase.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phrase {
    Computer,
    NumberOne,
    /// A personal address matched by the local transcript listener.
    Configured,
}

/// Whether this PC said the words itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Witness {
    Clear,
    Echo,
    Unknown,
}

/// What went wrong, in terms a person can act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    NoMicrophone,
    SignIn,
    /// The provider's quota is used up.
    Usage,
    Network,
    Recognition,
    Agent,
    Action,
    Voice,
    Disk,
    Timeout,
    Unknown,
}

/// A period in which speech counts without a wake phrase.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Window {
    /// The assistant needs something, or holds a result.
    Long,
    /// The matter may already be closed.
    Short,
}

/// Why an utterance was listened to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Began {
    Wake(Phrase),
    Window(Window),
    /// Speech right after the ending of that utterance.
    Continuation(UttId),
    Key,
    Typed,
    /// It was set aside, and the person said that it was meant for the assistant.
    Released,
}

impl Began {
    /// The complete words arrived at once, so there are no audio segments to gather.
    pub fn has_transcript(self) -> bool {
        matches!(self, Self::Typed | Self::Wake(_) | Self::Window(_))
    }
}

/// What ended an utterance. One that reached the greatest length has no ending, only a rest.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ending {
    /// An end phrase such as "over", followed by silence.
    Phrase(String),
    NoWords,
    /// The judge was this sure that the message was complete.
    Judge(f32),
    Command(Command),
    Key,
    MicLost,
}

/// How far an utterance has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Collecting,
    /// Waiting for the missing text.
    Settling,
    /// Cleaning up the text, and asking whether it was meant for the assistant.
    Checking,
    Sending,
    Sent,
}

/// Why an order was kept instead of carried out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeptWhy {
    Transcribe(Problem),
    NotSent(Problem),
    /// The assistant never confirmed it.
    MaybeSent,
    /// It failed after work had begun.
    MayHaveRun(Problem),
    TooLong,
    MicLost,
    Restarted,
}

/// Where an utterance ends up. Every utterance reaches exactly one of these.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rest {
    Done,
    /// Heard and saved, but not carried out.
    Kept(KeptWhy),
    /// Probably not meant for the assistant.
    Parked,
    Dropped,
    /// No words.
    Empty,
}

/// Whether an order can only be fulfilled by saying words aloud.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Words {
    Required,
    NotNeeded,
    Undecided,
}

/// Where things stand, as the assistant reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Received,
    Progress,
    Yes,
    No,
    /// Done; the result waits for instructions.
    Holding,
    NeedsInput,
    Unclear,
    Declined,
    Failed,
    Cancelled,
    /// Nothing is left for either side.
    Complete,
}

/// The assistant's statement of where things stand.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub state: State,
    pub note: String,
}

/// Why the assistant speaks, which decides what happens after the last word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    /// The reading itself was the job.
    Reading,
    /// A reply is possible but not needed.
    Answer,
    Question,
}

/// What a worker is allowed to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Searches and reads the web.
    Scout,
    /// Operates the window the person was in.
    Hands,
    /// Works with files and a shell in one folder.
    Builder,
}

/// How a worker's job ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Finished,
    /// Some of it is done; the report says what is missing.
    Partly,
    Failed,
    /// Somebody stopped it.
    Stopped,
    /// It was stopped because it made no progress.
    TimedOut,
}

/// How much permission a desk step needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    /// Any live order allows it.
    Free,
    /// The person's words must have asked for it.
    Named,
    /// The person must confirm this exact step.
    Confirm,
    Never,
}

/// One step of a desk series, in the form the assistant writes it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Step {
    Key {
        key: String,
        #[serde(default = "once")]
        times: u8,
        /// Pause between two presses.
        #[serde(default = "short_gap")]
        gap_ms: u16,
    },
    Wait {
        ms: u32,
    },
    /// A picture of the aimed window.
    Picture,
    Text {
        text: String,
    },
    Scroll {
        lines: i16,
    },
    Click {
        x: i32,
        y: i32,
        #[serde(default = "left_button")]
        button: u8,
    },
}

fn once() -> u8 {
    1
}

fn short_gap() -> u16 {
    50
}

fn left_button() -> u8 {
    1
}

/// Something the person says to GRUVE itself. It works while the assistant is down.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    Stop,
    /// Stop the foreground and its audio while allowing native jobs to finish.
    CutIn,
    /// Give the floor to a named correction without stopping unrelated jobs.
    YieldVoice,
    /// A local status question after a capture which never reached the agent.
    UnsentStatus {
        resumable: bool,
    },
    NeverMind,
    TryAgain,
    ThatWasForYou,
    Again,
    Sleep,
    Fresh,
    Compact,
    Explain,
    Approve,
    Refuse,
    Off,
    On,
}

/// A sound by its meaning. A sound pack decides what it sounds like. A new cue also belongs in
/// [`Cue::ALL`], otherwise its name cannot be read back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Cue {
    Listening,
    Transcribing,
    Transcribed,
    Sent,
    Closed,
    Kept,
    Working,
    /// Clean-up failed; the raw text goes on.
    Raw,
    ErrorTranscribe,
    ErrorSend,
    ErrorAction,
    ErrorEngine,
    Say(State),
    /// One soft note: call me when you are ready.
    Attention,
}

impl Cue {
    /// Every cue a pack has to provide.
    pub const ALL: [Cue; 24] = [
        Cue::Listening,
        Cue::Transcribing,
        Cue::Transcribed,
        Cue::Sent,
        Cue::Closed,
        Cue::Kept,
        Cue::Working,
        Cue::Raw,
        Cue::ErrorTranscribe,
        Cue::ErrorSend,
        Cue::ErrorAction,
        Cue::ErrorEngine,
        Cue::Say(State::Received),
        Cue::Say(State::Progress),
        Cue::Say(State::Yes),
        Cue::Say(State::No),
        Cue::Say(State::Holding),
        Cue::Say(State::NeedsInput),
        Cue::Say(State::Unclear),
        Cue::Say(State::Declined),
        Cue::Say(State::Failed),
        Cue::Say(State::Cancelled),
        Cue::Say(State::Complete),
        Cue::Attention,
    ];

    /// The name used on the wire and in sound packs.
    pub fn name(self) -> &'static str {
        match self {
            Cue::Listening => "engine.listening",
            Cue::Transcribing => "engine.transcribing",
            Cue::Transcribed => "engine.transcribed",
            Cue::Sent => "engine.sent",
            Cue::Closed => "engine.closed",
            Cue::Kept => "engine.kept",
            Cue::Working => "engine.working",
            Cue::Raw => "engine.raw",
            Cue::ErrorTranscribe => "error.transcribe",
            Cue::ErrorSend => "error.send",
            Cue::ErrorAction => "error.action",
            Cue::ErrorEngine => "error.engine",
            Cue::Say(State::Received) => "say.received",
            Cue::Say(State::Progress) => "say.progress",
            Cue::Say(State::Yes) => "say.yes",
            Cue::Say(State::No) => "say.no",
            Cue::Say(State::Holding) => "say.holding",
            Cue::Say(State::NeedsInput) => "say.needs_input",
            Cue::Say(State::Unclear) => "say.unclear",
            Cue::Say(State::Declined) => "say.declined",
            Cue::Say(State::Failed) => "say.failed",
            Cue::Say(State::Cancelled) => "say.cancelled",
            Cue::Say(State::Complete) => "say.complete",
            Cue::Attention => "say.attention",
        }
    }
}

impl From<Cue> for String {
    fn from(cue: Cue) -> String {
        cue.name().to_owned()
    }
}

impl TryFrom<String> for Cue {
    type Error = String;

    fn try_from(name: String) -> Result<Cue, String> {
        Cue::ALL
            .into_iter()
            .find(|cue| cue.name() == name)
            .ok_or_else(|| format!("unknown cue {name:?}"))
    }
}

/// Whether and why GRUVE listens at this moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EarState {
    Off,
    /// Only a wake phrase counts.
    Asleep,
    Capturing,
    /// Just after an ending: more speech still belongs to it.
    Tail,
    OpenLong,
    OpenShort,
    /// The assistant has something, but the person is talking.
    Knocking,
    /// The quiet beep has played; the person calls when they are ready.
    Knocked,
}

/// Why a wake phrase was not accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refused {
    Echo,
    OwnVoice,
    Dictation,
    /// The phrase stood where it does not count.
    Position,
}

/// What a running timer is for. At most one of each runs at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Timer {
    EndPhrase,
    JudgePause,
    JudgeAgain,
    NoWords,
    UttLong,
    UttMax,
    Tail,
    Window,
    WindowMax,
    KnockPause,
    KnockMax,
    Segment(SegId),
    /// Everything that was said before the end of the utterance has been told.
    Heard(UttId),
    Settle(UttId),
    Whole(UttId),
    Check(UttId),
    Accept(PromptId),
    First(PromptId),
    Start,
    Silent,
    Tick,
    NewSession,
    Compact,
    FirstAudio(SpeechId),
    VoiceStall(SpeechId),
    MediaResume,
}
