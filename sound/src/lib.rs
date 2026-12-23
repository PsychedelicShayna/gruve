//! Short sounds that tell where a dictation or conversation stands.
//!
//! A [`Pack`] gives every [`Cue`] its sound. The pack that comes with GRUVE is written as notes
//! and synthesized when it is loaded, so the repository holds no audio. [`Sound`] plays the
//! cues one after another, and speech, on the speaker or on a [`Tape`] in memory.

pub mod dictation;
mod fade;
mod level;
mod limiter;
mod meaning;
mod mixer;
mod pack;
mod resample;
mod score;
mod similarity;
mod sound;
mod speaker;
mod speech;
mod tape;
mod voice;

pub use gruve_events::{Cue, SpeechId, State};
pub use level::true_peak;
pub use meaning::meaning;
pub use mixer::{Heard, Played};
pub use pack::Pack;
pub use similarity::Picture;
pub use sound::{Output, Sound};
pub use speech::{Progress, SpeechFeed};
pub use tape::Tape;

/// Everything is rendered and played at this rate, in one channel.
pub const SAMPLE_RATE: u32 = 48_000;
