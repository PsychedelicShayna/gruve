//! One scenario in one private network: its share of the samples, for every variant.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use std::{env, fs, process, thread};

use serde::{Deserialize, Serialize};

use crate::driver::{Controller, Setup};
use crate::stand_in::{StandIn, TRANSCRIPT};
use crate::{Result, link, profile, stages};

#[derive(Serialize, Deserialize, Clone)]
pub struct Variant {
    pub name: String,
    pub root: PathBuf,
}

#[derive(Serialize, Deserialize)]
pub struct Lane {
    pub scenario: String,
    pub provider: String,
    pub clip: PathBuf,
    pub variants: Vec<Variant>,
    pub silero: PathBuf,
    pub python: PathBuf,
    /// Which samples to take. The number of each decides when recognition ends.
    pub samples: Vec<usize>,
    /// How many samples all lanes take together.
    pub total: usize,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Sample {
    pub scenario: String,
    pub variant: String,
    pub index: usize,
    /// The first dictation after the engine starts.
    pub cold: bool,
    pub start_to_mic_ms: f64,
    pub stop_to_text_ms: f64,
    pub stages: BTreeMap<String, f64>,
    pub connections_after_stop: usize,
    /// Requests the text had to wait for.
    pub requests_after_stop: usize,
    pub bytes_sent: usize,
}

impl Sample {
    /// Everything except recognition: the part this repository can shorten.
    pub fn overhead_ms(&self) -> f64 {
        self.stop_to_text_ms - self.stages["recognising"]
    }
}

pub fn ms(from: Instant, to: Instant) -> f64 {
    to.saturating_duration_since(from).as_secs_f64() * 1000.0
}

/// Scratch space that goes away with the lane. Socket paths must stay short.
pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new() -> Result<Self> {
        let path = env::temp_dir().join(format!("gruve-bench-{}", process::id()));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Lane {
    pub fn run(&self) -> Result<Vec<Sample>> {
        let profile = profile::profile(&self.provider);
        let rtt = Duration::from_secs_f64(profile.rtt_ms / 1000.0);
        let scratch = Scratch::new()?;
        link::shape(profile.host, profile.rtt_ms, profile::UPLINK_MBIT, &scratch.0)?;
        let authority = scratch.0.join("authority.pem");
        let server = StandIn::start(profile, &authority)?;

        let mut controllers = Vec::new();
        for (n, variant) in self.variants.iter().enumerate() {
            let setup = Setup { root: &variant.root, python: &self.python, silero: &self.silero, clip: &self.clip,
                                authority: &authority, home: scratch.0.join(n.to_string()) };
            controllers.push((variant, Controller::start(&setup, profile)?));
        }

        let mut samples = Vec::new();
        for (turn, &index) in self.samples.iter().enumerate() {
            // Alternate who goes first, so a drifting machine does not favour one variant.
            let mut order: Vec<_> = controllers.iter().collect();
            if index % 2 == 1 {
                order.reverse();
            }
            for (variant, controller) in order {
                server.begin((index as f64 + 0.5) / self.total as f64);
                let d = controller.dictate()?;
                if d.text.trim() != TRANSCRIPT {
                    return Err(format!("{}: delivered {:?}", self.scenario, d.text).into());
                }
                let log = server.log();
                let waited = |r: &&crate::stand_in::Request| r.replied > d.stop_pressed && r.first_byte < d.delivered;
                samples.push(Sample {
                    scenario: self.scenario.clone(),
                    variant: variant.name.clone(),
                    index,
                    cold: turn == 0,
                    start_to_mic_ms: ms(d.start_pressed, d.mic_open),
                    stop_to_text_ms: ms(d.stop_pressed, d.delivered),
                    stages: stages::split(d.stop_pressed, d.mic_closed, d.delivered, &log, rtt),
                    connections_after_stop: log.connections.iter()
                        .filter(|c| stages::opened(c, rtt) > d.stop_pressed && c.accepted < d.delivered).count(),
                    requests_after_stop: log.requests.iter().filter(waited).count(),
                    bytes_sent: log.requests.iter().map(|r| r.bytes).sum(),
                });
                // Remote files are deleted after the text is delivered. Let that finish.
                thread::sleep(Duration::from_millis(1500));
                server.hang_up();
            }
        }
        Ok(samples)
    }
}
