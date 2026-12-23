//! Decides which cue is heard when, and mixes it into the output.
//!
//! This runs inside the audio callback, which must never wait. Everything it needs is prepared
//! beforehand: it allocates nothing, takes no lock and opens no file.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gruve_events::{Cue, State};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::{Pack, SAMPLE_RATE};

/// Silence between two cues, so that they are heard as two.
const PAUSE_BETWEEN_CUES: u64 = samples_in_ms(120);
/// After this long, a passing remark is no longer true. Only time in which something could be
/// heard counts, not the time in which an audio device wakes up.
const STALE_AFTER: u64 = samples_in_ms(1500);
const STOP_FADE: u64 = samples_in_ms(10);
/// More cues than this never wait. It is half a minute of sound.
const QUEUE_LENGTH: usize = 64;

const fn samples_in_ms(ms: u64) -> u64 {
    ms * SAMPLE_RATE as u64 / 1000
}

fn duration_of(samples: u64) -> Duration {
    Duration::from_nanos(samples * 1_000_000_000 / u64::from(SAMPLE_RATE))
}

pub enum Order {
    Play { cue: Cue, gain: f32, asked_by: u64 },
    Stop { asked_by: u64 },
}

/// A cue that was heard to its end, with the time of its first and last sample.
/// A silent cue counts as heard at once, because others wait for its end.
///
/// Times count from the start of a tape, or are those of the system's monotonic clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Played {
    pub cue: Cue,
    /// The number that came with the request.
    pub asked_by: u64,
    pub start: Duration,
    pub end: Duration,
}

struct Waiting {
    cue: Cue,
    asked_by: u64,
    gain: f32,
    since: u64,
}

struct Playing {
    cue: Cue,
    asked_by: u64,
    sound: Arc<[f32]>,
    gain: f32,
    position: usize,
    start: Duration,
    /// Samples left until silence, once it is being faded out.
    fade_left: Option<u64>,
}

impl Playing {
    fn next_sample(&mut self) -> f32 {
        let fade = match &mut self.fade_left {
            Some(left) => {
                *left = left.saturating_sub(1);
                *left as f32 / STOP_FADE as f32
            }
            None => 1.0,
        };
        let sample = self.sound[self.position] * self.gain * fade;
        self.position += 1;
        sample
    }

    fn is_over(&self) -> bool {
        self.position == self.sound.len() || self.fade_left == Some(0)
    }
}

/// GRUVE's own cues go before those of the assistant.
fn is_from_engine(cue: Cue) -> bool {
    !matches!(cue, Cue::Say(_) | Cue::Attention)
}

fn is_passing_remark(cue: Cue) -> bool {
    matches!(
        cue,
        Cue::Transcribing | Cue::Transcribed | Cue::Working | Cue::Say(State::Progress)
    )
}

pub struct Mixer {
    sounds: HashMap<Cue, Arc<[f32]>>,
    orders: Consumer<Order>,
    played: Producer<Played>,
    waiting: Vec<Waiting>,
    playing: Option<Playing>,
    /// Samples mixed so far.
    now: u64,
    /// No cue starts before this sample.
    pause_until: u64,
}

impl Mixer {
    /// The mixer, the way to give it orders, and what it reports back.
    pub fn new(pack: &Pack) -> (Mixer, Producer<Order>, Consumer<Played>) {
        // One place more, so that "stop" always fits.
        let (order_sender, orders) = RingBuffer::new(QUEUE_LENGTH + 1);
        let (played, played_receiver) = RingBuffer::new(QUEUE_LENGTH);
        let mixer = Mixer {
            sounds: Cue::ALL.map(|cue| (cue, pack.sound(cue).clone())).into(),
            orders,
            played,
            waiting: Vec::with_capacity(QUEUE_LENGTH),
            playing: None,
            now: 0,
            pause_until: 0,
        };
        (mixer, order_sender, played_receiver)
    }

    fn add_to_queue(&mut self, cue: Cue, gain: f32, asked_by: u64) {
        if matches!(cue, Cue::Transcribed | Cue::Sent) {
            // The text is there, so "still recognising" would be wrong.
            self.waiting
                .retain(|waiting| waiting.cue != Cue::Transcribing);
        }
        if self.waiting.len() < QUEUE_LENGTH {
            self.waiting.push(Waiting {
                cue,
                asked_by,
                gain,
                since: self.now,
            });
        }
    }

    fn stop(&mut self, asked_by: u64) {
        self.waiting.clear();
        self.pause_until = self.now;
        if let Some(playing) = &mut self.playing {
            playing.fade_left.get_or_insert(STOP_FADE);
        }
        self.add_to_queue(Cue::Say(State::Cancelled), 1.0, asked_by);
    }

    fn take_orders(&mut self) {
        while let Ok(order) = self.orders.pop() {
            match order {
                Order::Play {
                    cue,
                    gain,
                    asked_by,
                } => self.add_to_queue(cue, gain, asked_by),
                Order::Stop { asked_by } => self.stop(asked_by),
            }
        }
    }

    /// `heard_at` is when the next sample will be heard.
    fn start_next_cue(&mut self, heard_at: Duration) {
        let now = self.now;
        self.waiting.retain(|waiting| {
            !is_passing_remark(waiting.cue) || now - waiting.since <= STALE_AFTER
        });
        if self.waiting.is_empty() {
            return;
        }

        let next = self
            .waiting
            .iter()
            .position(|waiting| is_from_engine(waiting.cue))
            .unwrap_or(0);
        let Waiting {
            cue,
            asked_by,
            gain,
            ..
        } = self.waiting.remove(next);
        self.playing = Some(Playing {
            cue,
            asked_by,
            sound: self.sounds[&cue].clone(),
            gain,
            position: 0,
            start: heard_at,
            fade_left: None,
        });
    }

    fn finish_cue_if_over(&mut self, heard_at: Duration) {
        let Some(playing) = self.playing.take_if(|playing| playing.is_over()) else {
            return;
        };

        let was_stopped = playing.fade_left.is_some();
        if was_stopped {
            return;
        }

        let was_audible = playing.position > 0;
        if was_audible {
            self.pause_until = self.now + PAUSE_BETWEEN_CUES;
        }
        // Nobody reads the reports if this fails, and the sound matters more.
        let _ = self.played.push(Played {
            cue: playing.cue,
            asked_by: playing.asked_by,
            start: playing.start,
            end: heard_at,
        });
    }

    /// Fills `block` with the next samples. The first one will be heard at `block_start`.
    pub fn mix(&mut self, block: &mut [f32], block_start: Duration) {
        self.take_orders();
        for (index, sample) in block.iter_mut().enumerate() {
            let heard_at = block_start + duration_of(index as u64);

            while self.playing.is_none() && !self.waiting.is_empty() && self.now >= self.pause_until
            {
                self.start_next_cue(heard_at);
                // A silent cue is over before it has begun.
                self.finish_cue_if_over(heard_at);
            }

            *sample = self.playing.as_mut().map_or(0.0, Playing::next_sample);
            self.now += 1;
            self.finish_cue_if_over(block_start + duration_of(index as u64 + 1));
        }
    }
}
