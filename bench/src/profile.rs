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
    /// Recognition ends at a different moment in each sample, spread evenly over this
    /// range. A fixed time, or a range shorter than the polling interval, would favour whichever
    /// interval happens to line up.
    pub spread_ms: f64,
}

impl Profile {
    /// `phase` is in 0..1 and is the sample's place in the spread.
    pub fn processing(&self, audio_seconds: f64, phase: f64) -> Duration {
        let ms = self.process_ms + self.process_per_second_ms * audio_seconds + self.spread_ms * phase;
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
              process_ms: 800.0, process_per_second_ms: 40.0, spread_ms: 2400.0 },
    Profile { provider: "assemblyai", engine: "assemblyai", host: "api.assemblyai.com", rtt_ms: 214.0, serve_ms: 15.0,
              process_ms: 1500.0, process_per_second_ms: 40.0, spread_ms: 2400.0 },
    Profile { provider: "openai", engine: "openai/gpt-transcribe", host: "api.openai.com", rtt_ms: 11.0, serve_ms: 0.0,
              process_ms: 600.0, process_per_second_ms: 40.0, spread_ms: 0.0 },
    Profile { provider: "xai", engine: "xai", host: "api.x.ai", rtt_ms: 11.0, serve_ms: 0.0,
              process_ms: 400.0, process_per_second_ms: 40.0, spread_ms: 0.0 },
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

pub fn profile(provider: &str) -> &'static Profile {
    PROFILES.iter().find(|p| p.provider == provider).expect("scenario names a known provider")
}
