//! The types that GRUVE's parts exchange during a conversation.
//!
//! Whatever happens is an [`Event`]: a sentence was heard, the assistant answered, a timer
//! ran out. The conversation machine reads events and returns [`Effect`]s, which the service
//! carries out. Sound, overlay, status bar and tests all follow the same numbered stream.
//!
//! This crate holds types only. It decides nothing.

mod effect;
mod event;
mod ids;
mod prompting;
mod stream;
mod words;

pub use effect::{Clock, Effect};
pub use event::{Compaction, Event, LiveCaption, LiveIndicator, LiveSource, Tool};
pub use ids::{AskId, CallId, PromptId, SegId, SpeechId, UttId, WorkerId};
pub use prompting::{Aloud, News, OrderFacts, Prompting};
pub use stream::{
    Envelope, KeptOrder, Line, OpenAsk, OpenUtterance, ParkedSpeech, RunningWorker, SegmentText,
    Snapshot, Speaking, Subscribe, VERSION,
};
pub use words::{
    Began, Class, Command, Cue, EarState, Ending, KeptWhy, Kind, Outcome, Phrase, Problem, Purpose,
    Refused, Report, Rest, Stage, State, Step, Timer, Window, Witness, Words,
};
