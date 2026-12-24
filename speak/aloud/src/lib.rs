//! Reads a text aloud and tells how far it is.
//!
//! A [`Voice`] turns one sentence after another into samples, and [`Mouth`] plays them through
//! [`gruve_sound`]. It never opens a speaker itself. What it tells are the `voice.*` events of the
//! conversation, and they follow what was heard, not what was synthesized.

mod local;
mod mouth;
mod sentences;
mod voice;

pub use local::LocalVoice;
pub use mouth::Mouth;
pub use sentences::split_into_sentences;
pub use voice::Voice;
