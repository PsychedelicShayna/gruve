//! An output in memory. Time passes only when the owner says so, which lets a test look at
//! exactly what would have been heard.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use rtrb::Consumer;

use crate::SAMPLE_RATE;
use crate::mixer::{Mixer, Played};
use crate::sound::Listeners;

/// As with a speaker, reports are fetched often, because few of them can wait.
const BLOCK_LENGTH: usize = 1024;

struct Recording {
    mixer: Mixer,
    played: Consumer<Played>,
    listeners: Listeners,
    samples: Vec<f32>,
}

/// Give a clone of it to [`Output::Memory`](crate::Output::Memory).
#[derive(Clone, Default)]
pub struct Tape(Arc<Mutex<Option<Recording>>>);

impl Tape {
    pub(crate) fn insert(&self, mixer: Mixer, played: Consumer<Played>, listeners: Listeners) {
        let recording = Recording {
            mixer,
            played,
            listeners,
            samples: Vec::new(),
        };
        *self.0.lock().unwrap() = Some(recording);
    }

    /// Records what is heard during the next `length`.
    pub fn advance(&self, length: Duration) {
        let mut recording = self.0.lock().unwrap();
        let Some(recording) = recording.as_mut() else {
            return;
        };

        let already_heard = recording.samples.len();
        let added = (length.as_secs_f64() * f64::from(SAMPLE_RATE)).round() as usize;
        recording.samples.resize(already_heard + added, 0.0);

        let mut position = already_heard;
        for block in recording.samples[already_heard..].chunks_mut(BLOCK_LENGTH) {
            let heard_at = Duration::from_secs_f64(position as f64 / f64::from(SAMPLE_RATE));
            recording.mixer.mix(block, heard_at);
            position += block.len();
            while let Ok(played) = recording.played.pop() {
                recording.listeners.tell(played);
            }
        }
    }

    /// Everything heard so far, at [`SAMPLE_RATE`].
    pub fn samples(&self) -> Vec<f32> {
        self.0
            .lock()
            .unwrap()
            .as_ref()
            .map_or_else(Vec::new, |recording| recording.samples.clone())
    }
}
