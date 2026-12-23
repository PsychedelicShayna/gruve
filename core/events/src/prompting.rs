//! What a prompt to the assistant says, as facts.
//!
//! The machine states the facts and never writes prompt text. The service adds what the
//! machine cannot know, such as the window title.

use serde::{Deserialize, Serialize};

use crate::{AskId, Began, Outcome, Report, UttId, Words, WorkerId};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Prompting {
    Order(OrderFacts),
    News(Vec<News>),
}

/// An order from the person.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OrderFacts {
    pub utt: UttId,
    pub began: Began,
    pub words: Words,
    /// Absent when cleaning up the text failed.
    pub cleaned: Option<String>,
    pub raw: String,
    pub held: Option<Report>,
    pub workers: Vec<WorkerId>,
    /// The last run closed because nobody answered.
    pub closed_unanswered: bool,
    /// Speech was stopped at this sentence, counted from 1, of so many.
    pub speech_stopped: Option<(u16, u16)>,
    /// Earlier orders that did not arrive.
    pub missing: Vec<UttId>,
    /// Sent again; the first attempt may have run.
    pub resend: bool,
    /// What the assistant does not know yet, oldest first. It is told before the order.
    pub news: Vec<News>,
}

/// Something that happened and that the assistant has to know. It is never an order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum News {
    Worker {
        worker: WorkerId,
        outcome: Outcome,
        report: String,
        aloud: Option<Aloud>,
        /// It was started before the fresh conversation.
        from_before: bool,
    },
    SpeechFinished,
    SpeechFailed,
    Asked {
        ask: AskId,
        what: String,
    },
    Refused {
        what: String,
        why: String,
    },
    /// The turn ended and the person learned nothing.
    Unreported,
    LostInRestart {
        worker: WorkerId,
    },
}

/// What the assistant learns about a text that is ready to be read aloud.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Aloud {
    pub chars: u32,
    pub begins: String,
}
