//! What each stand-in imitates, and which dictations are timed against it.

use std::time::Duration;

pub struct Profile {
    pub provider: &'static str,
    /// Name the dictation controller knows the engine by.
    pub engine: &'static str,
    pub host: &'static str,
    /// Measured as TCP connect time from one workstation; see README.
    pub rtt_ms: f64,
    /// Time the provider spends on a request that does no recognition. A guess that stays in the
    /// result; zero where every request recognises speech.
    pub serve_ms: f64,
    /// Recognition time: a fixed part, and a part per second of audio.
    pub process_ms: f64,
    pub process_per_second_ms: f64,
    /// The samples spread their recognition times evenly over this range. A fixed time would favour
    /// whichever polling interval happens to line up. More samples fill the same range more finely.
    pub range_ms: f64,
}

impl Profile {
    /// `position` is the sample's place in the range, from 0 to 1.
    pub fn processing(&self, audio_seconds: f64, position: f64) -> Duration {
        let ms = self.process_ms + self.process_per_second_ms * audio_seconds + self.range_ms * position;
        Duration::from_secs_f64(ms / 1000.0)
    }
}

/// The budget holds for these two: another number of samples ends recognition at other moments,
/// and another number of lanes changes how many dictations come first after a start.
pub const SAMPLES: usize = 12;
pub const LANES: usize = 6;

pub const UPLINK_MBIT: u32 = 40;

pub const PROFILES: [Profile; 4] = [
    Profile { provider: "soniox", engine: "soniox", host: "api.soniox.com", rtt_ms: 134.0, serve_ms: 15.0,
              process_ms: 800.0, process_per_second_ms: 40.0, range_ms: 2400.0 },
    Profile { provider: "assemblyai", engine: "assemblyai", host: "api.assemblyai.com", rtt_ms: 214.0, serve_ms: 15.0,
              process_ms: 1500.0, process_per_second_ms: 40.0, range_ms: 2400.0 },
    Profile { provider: "openai", engine: "openai/gpt-transcribe", host: "api.openai.com", rtt_ms: 11.0, serve_ms: 0.0,
              process_ms: 600.0, process_per_second_ms: 40.0, range_ms: 0.0 },
    Profile { provider: "xai", engine: "xai", host: "api.x.ai", rtt_ms: 11.0, serve_ms: 0.0,
              process_ms: 400.0, process_per_second_ms: 40.0, range_ms: 0.0 },
];

/// (scenario name, provider, clip)
pub const SCENARIOS: [(&str, &str, &str); 6] = [
    ("soniox/short", "soniox", "short"),
    ("soniox/paused", "soniox", "paused"),
    ("assemblyai/short", "assemblyai", "short"),
    ("assemblyai/paused", "assemblyai", "paused"),
    ("openai/paused", "openai", "paused"),
    ("xai/paused", "xai", "paused"),
];

/// (scenario name, text) for speech, all through xAI.
pub const SPEECH: [(&str, &str); 2] = [("speech/paragraph", "paragraph"), ("speech/page", "page")];

/// How long xAI took before any sound arrived, fitted to a few real requests: a fixed part, and a
/// part per character. Nearly all of the sound then came at once.
pub const VOICE_WAIT_MS: f64 = 650.0;
pub const VOICE_WAIT_PER_CHARACTER_MS: f64 = 1.7;
/// Samples a second, mono, 16 bits: what the dispatcher asks for.
pub const VOICE_RATE: usize = 24_000;
/// Length of the sound. A guess at a normal reading speed.
pub const VOICE_CHARACTERS_PER_SECOND: usize = 15;

/// What the stand-in returns for a text: every letter as a run of samples with its own value, so
/// that the player can tell which part it was given.
pub fn sound(text: &str) -> Vec<u8> {
    text.chars().flat_map(|c| (c as u16).to_le_bytes().repeat(VOICE_RATE / VOICE_CHARACTERS_PER_SECOND)).collect()
}

/// The text behind such samples, or nothing if they were cut or mixed up.
pub fn heard(sound: &[u8]) -> Option<String> {
    sound.chunks(VOICE_RATE / VOICE_CHARACTERS_PER_SECOND * 2).map(|letter| {
        let whole = letter.len() == VOICE_RATE / VOICE_CHARACTERS_PER_SECOND * 2;
        let value = u16::from_le_bytes([letter[0], *letter.get(1)?]);
        (whole && letter.chunks(2).all(|s| s == value.to_le_bytes())).then(|| char::from_u32(value.into()))?
    }).collect()
}

pub fn profile(provider: &str) -> &'static Profile {
    PROFILES.iter().find(|p| p.provider == provider).expect("scenario names a known provider")
}
