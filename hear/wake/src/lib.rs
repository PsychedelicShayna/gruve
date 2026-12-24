//! Hears the wake phrases in samples that the caller passes in.
//!
//! Nothing here opens a microphone, writes a file or prints what it heard.

mod spotter;

pub use gruve_events::Phrase;
pub use spotter::{CannotLoad, Model, Sound, Spotted, Spotter};

/// Everything is heard at this rate, in one channel.
pub const SAMPLE_RATE: u32 = 16_000;
