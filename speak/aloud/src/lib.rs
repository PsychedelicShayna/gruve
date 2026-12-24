//! Reads a text aloud, sentence by sentence.

mod local;
mod sentences;
mod voice;

pub use local::LocalVoice;
pub use sentences::split_into_sentences;
pub use voice::Voice;
