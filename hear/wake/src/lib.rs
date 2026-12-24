//! Hears the wake phrases in samples that the caller passes in.
//!
//! Nothing here opens a microphone, writes a file or prints what it heard.

mod second_listen;
mod spotter;
mod witness;
mod words;

pub use gruve_events::{Phrase, Witness};
pub use second_listen::{AGAIN_AFTER, Dropped, complete, listen_again};
pub use spotter::{CannotLoad, Model, Sound, Spotted, Spotter};
pub use witness::{judge_segment, judge_wake, listen_to_playback, remove_playback};
pub use words::Around;

/// Everything is heard at this rate, in one channel.
pub const SAMPLE_RATE: u32 = 16_000;
