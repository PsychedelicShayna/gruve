//! Short sounds that tell where a dictation or conversation stands.

mod level;
mod resample;
mod score;
mod voice;

/// Everything is rendered and played at this rate, in one channel.
pub const SAMPLE_RATE: u32 = 48_000;
