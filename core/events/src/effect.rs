//! Everything the machine can ask the service to do.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{
    AskId, CallId, Cue, Event, Kind, PromptId, Prompting, SegId, SpeechId, Step, Timer, UttId,
    WorkerId,
};

/// The clock a timer runs on. Timers about speech count audio, so that a delay in recognition
/// does not look like silence. The beginning of speech is noticed a little later than it is said,
/// so such a timer only fires once everything that began before its moment has been told.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Clock {
    Audio,
    Mono,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "effect", rename_all = "snake_case")]
pub enum Effect {
    /// Publish this event.
    Emit(Event),
    /// `trim_db` is added to the cue's own level.
    Cue {
        cue: Cue,
        trim_db: i8,
    },
    /// Start a timer, replacing one of the same name. `after` is in whole milliseconds.
    Set {
        timer: Timer,
        generation: u32,
        clock: Clock,
        #[serde(rename = "after_ms", with = "milliseconds")]
        after: Duration,
    },
    Clear {
        timer: Timer,
    },
    /// `local` forbids a cloud engine.
    TranscribeSegment {
        utt: UttId,
        seg: SegId,
        local: bool,
    },
    /// Everything from the first piece of speech in the utterance to its last. What belongs to it is
    /// written down in the README of `converse/machine`.
    TranscribeWhole {
        utt: UttId,
        local: bool,
    },
    /// `text` is everything said so far, or the final text once that is known.
    AskJudge {
        ask: AskId,
        utt: UttId,
        text: String,
        silence_ms: u32,
    },
    CancelJudge {
        ask: AskId,
    },
    Shape {
        utt: UttId,
        raw: String,
    },
    StartAgent,
    /// During a turn, an order interrupts and news waits for the end.
    Prompt {
        prompt: PromptId,
        body: Prompting,
    },
    /// End the turn, and leave nothing queued.
    StopAgent,
    AbortRetry,
    ProbeAgent,
    NewSession,
    Compact {
        request: u64,
    },
    /// Retire the program holding the compact RPC before reusing the session.
    CancelCompact,
    AnswerTool {
        call: CallId,
        text: String,
        error: bool,
    },
    StartWorker {
        worker: WorkerId,
        kind: Kind,
        task: String,
        steps: Vec<Step>,
        folder: Option<String>,
        order: UttId,
        /// Only for steps: the other orders that they may be for, because nobody can tell.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        others: Vec<UttId>,
    },
    TellWorker {
        worker: WorkerId,
        task: String,
        steps: Vec<Step>,
        order: UttId,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        others: Vec<UttId>,
    },
    /// It is not needed any more. It can have finished everything.
    StopWorker {
        worker: WorkerId,
    },
    AnswerAsk {
        ask: AskId,
        allow: bool,
    },
    /// Let go of every key and button.
    ReleaseDesk,
    /// `fallback` uses the local voice. `from` is the sentence to begin with,
    /// counted from 1.
    Speak {
        speech: SpeechId,
        text: String,
        fallback: bool,
        from: u16,
    },
    PauseSpeech {
        speech: SpeechId,
    },
    StopSpeech {
        speech: SpeechId,
    },
    PauseMedia,
    ResumeMedia,
    /// Move the recording from memory to the order folder.
    KeepAudio {
        utt: UttId,
    },
    DropAudio {
        utt: UttId,
    },
}

impl Effect {
    /// Whether carrying this out can take what was said, or anything made from it, off the machine.
    ///
    /// Every effect is listed, so that a new one cannot be forgotten here.
    pub fn leaves_machine(&self) -> bool {
        match self {
            Effect::Compact { .. }
            | Effect::AskJudge { .. }
            | Effect::Shape { .. }
            | Effect::Prompt { .. }
            | Effect::StartWorker { .. }
            | Effect::TellWorker { .. } => true,
            Effect::TranscribeSegment { local, .. } | Effect::TranscribeWhole { local, .. } => {
                !local
            }
            Effect::Speak { fallback, .. } => !fallback,
            // Tool answers reach the assistant's provider, but never repeat what was heard.
            Effect::AnswerTool { .. }
            | Effect::Emit(_)
            | Effect::Cue { .. }
            | Effect::Set { .. }
            | Effect::Clear { .. }
            | Effect::CancelJudge { .. }
            | Effect::StartAgent
            | Effect::StopAgent
            | Effect::CancelCompact
            | Effect::AbortRetry
            | Effect::ProbeAgent
            | Effect::NewSession
            | Effect::StopWorker { .. }
            | Effect::AnswerAsk { .. }
            | Effect::ReleaseDesk
            | Effect::PauseSpeech { .. }
            | Effect::StopSpeech { .. }
            | Effect::PauseMedia
            | Effect::ResumeMedia
            | Effect::KeepAudio { .. }
            | Effect::DropAudio { .. } => false,
        }
    }
}

mod milliseconds {
    use std::time::Duration;

    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(after: &Duration, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u64(after.as_millis() as u64)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Duration, D::Error> {
        u64::deserialize(deserializer).map(Duration::from_millis)
    }
}
