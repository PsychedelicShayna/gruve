//! Numbers that name one thing each. A number is never used twice for the same kind of thing in
//! one journal. The judge's questions and the desk's are counted separately.

use serde::{Deserialize, Serialize};

macro_rules! numbered {
    ($($(#[$meta:meta])* $name:ident($number:ty);)*) => {$(
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        pub struct $name(pub $number);
    )*};
}

numbered! {
    /// Everything said from a wake phrase (or in a window) to its ending.
    UttId(u64);
    /// One stretch of speech between two pauses.
    SegId(u64);
    /// A question to the judge, or to the person about a desk step.
    AskId(u64);
    /// One prompt sent to the assistant.
    PromptId(u64);
    /// One worker. The assistant knows number 1 as `w1`.
    WorkerId(u32);
    /// One text that is spoken aloud.
    SpeechId(u32);
}

/// The agent's own name for a tool call.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CallId(pub String);
