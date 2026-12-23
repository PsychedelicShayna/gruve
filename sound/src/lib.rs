//! Short sounds that tell where a dictation or conversation stands.
//!
//! A [`Pack`] gives every [`Cue`] its sound. The pack that comes with GRUVE is written as notes
//! and synthesized when it is loaded, so the repository holds no audio. [`Sound`] plays the
//! cues one after another, on the speaker or on a [`Tape`] in memory.

pub mod dictation;
mod level;
mod meaning;
mod mixer;
mod pack;
mod resample;
mod score;
mod sound;
mod speaker;
mod tape;
mod voice;

pub use gruve_events::{Cue, State};
pub use meaning::meaning;
pub use mixer::Played;
pub use pack::Pack;
pub use sound::{Output, Sound};
pub use tape::Tape;

/// Everything is rendered and played at this rate, in one channel.
pub const SAMPLE_RATE: u32 = 48_000;
