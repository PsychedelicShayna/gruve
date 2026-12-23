//! Decides which cue is heard when, and mixes cues and speech into the output.
//!
//! This runs inside the audio callback, which must never wait. Everything it needs is prepared
//! beforehand: it allocates nothing, takes no lock and opens no file.

use std::collections::HashMap;
use std::sync::{Arc, Weak};
use std::time::Duration;

use gruve_events::{Cue, SpeechId, State};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::fade::Fade;
use crate::limiter::{self, Limiter};
use crate::speech::Speaking;
use crate::{Pack, SAMPLE_RATE};

/// Silence after a cue, so that they are heard as two.
const PAUSE_BETWEEN_CUES: u64 = samples_in_ms(120);
/// After this long, a passing remark is no longer true. Only time in which something could be
/// heard counts, not the time in which an audio device wakes up.
const STALE_AFTER: u64 = samples_in_ms(1500);
/// After this long, a cue of the assistant no longer waits for the end of a sentence.
const LONGEST_SENTENCE_WAIT: u64 = samples_in_ms(1500);
const STOP_FADE: u64 = samples_in_ms(10);
const WAKE_FADE: u64 = samples_in_ms(30);
/// While a cue plays, speech is 12 dB quieter.
const DUCKED: f32 = 0.251;
const DUCK_PER_SAMPLE: f32 = (1.0 - DUCKED) / samples_in_ms(20) as f32;
const RISE_PER_SAMPLE: f32 = (1.0 - DUCKED) / samples_in_ms(150) as f32;
/// More cues than this never wait. It is half a minute of sound.
const QUEUE_LENGTH: usize = 64;
/// Two are usual, one that is heard and one that is prepared; the rest is reserve. The owner of the
/// mixer must not order more at once.
pub const MOST_SPEECHES: usize = 8;

const fn samples_in_ms(ms: u64) -> u64 {
    ms * SAMPLE_RATE as u64 / 1000
}

fn duration_of(samples: u64) -> Duration {
    Duration::from_nanos(samples * 1_000_000_000 / u64::from(SAMPLE_RATE))
}

pub enum Order {
    Play { cue: Cue, gain: f32, asked_by: u64 },
    Stop { asked_by: u64 },
    Speak(Speaking),
    FadeSpeech { id: SpeechId, length: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heard {
    /// `asked_by` is the number that came with the request.
    Cue {
        cue: Cue,
        asked_by: u64,
    },
    Speech(SpeechId),
}

/// Something that was heard to its end, with the time of its first and last sample.
/// A silent cue counts as heard at once, because others wait for its end.
///
/// Times count from the start of a tape, or are those of the system's monotonic clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Played {
    pub what: Heard,
    pub start: Duration,
    pub end: Duration,
}

/// What comes back from the audio callback.
pub struct Reports {
    pub played: Consumer<Played>,
    /// Speech that is over. Whoever takes it frees its memory, which the callback must not do.
    pub retired: Consumer<Speaking>,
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
    fade: Option<Fade>,
}

impl Playing {
    fn next_sample(&mut self) -> f32 {
        let fade = self.fade.as_mut().map_or(1.0, Fade::next_gain);
        let sample = self.sound[self.position] * self.gain * fade;
        self.position += 1;
        sample
    }

    fn is_over(&self) -> bool {
        self.position == self.sound.len() || self.fade.as_ref().is_some_and(Fade::is_over)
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
    retired: Producer<Speaking>,
    waiting: Vec<Waiting>,
    playing: Option<Playing>,
    /// The first one is heard now, or as soon as it is its turn.
    speeches: Vec<Speaking>,
    speech_gain: f32,
    limiter: Limiter,
    /// Samples mixed so far.
    now: u64,
    /// Nothing starts before this sample.
    pause_until: u64,
    /// Lets others see whether the mixer still exists.
    lifetime: Arc<()>,
}

impl Mixer {
    /// The mixer, the way to give it orders, and what it reports back.
    pub fn new(pack: &Pack) -> (Mixer, Producer<Order>, Reports) {
        // One place more, so that "stop" always fits.
        let (order_sender, orders) = RingBuffer::new(QUEUE_LENGTH + 1);
        let (played, played_receiver) = RingBuffer::new(QUEUE_LENGTH + MOST_SPEECHES);
        let (retired, retired_receiver) = RingBuffer::new(MOST_SPEECHES);
        let reports = Reports {
            played: played_receiver,
            retired: retired_receiver,
        };
        let mixer = Mixer {
            sounds: Cue::ALL.map(|cue| (cue, pack.sound(cue).clone())).into(),
            orders,
            played,
            retired,
            waiting: Vec::with_capacity(QUEUE_LENGTH),
            playing: None,
            speeches: Vec::with_capacity(MOST_SPEECHES),
            speech_gain: 1.0,
            limiter: Limiter::new(),
            now: 0,
            pause_until: 0,
            lifetime: Arc::new(()),
        };
        (mixer, order_sender, reports)
    }

    pub fn lifetime(&self) -> Weak<()> {
        Arc::downgrade(&self.lifetime)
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

    fn end_speech(&mut self, length: u64) {
        for speech in &mut self.speeches {
            speech.fade_out(length);
        }
    }

    fn stop(&mut self, asked_by: u64) {
        self.waiting.clear();
        self.pause_until = self.now;
        if let Some(playing) = &mut self.playing {
            playing.fade.get_or_insert(Fade::over(STOP_FADE));
        }
        self.end_speech(STOP_FADE);
        self.add_to_queue(Cue::Say(State::Cancelled), 1.0, asked_by);
    }

    fn report(&mut self, played: Played) {
        // Nobody reads the reports if this fails, and the sound matters more.
        let _ = self.played.push(played);
    }

    fn take_orders(&mut self) {
        while let Ok(order) = self.orders.pop() {
            match order {
                Order::Play {
                    cue,
                    gain,
                    asked_by,
                } => {
                    if cue == Cue::Listening {
                        // Nobody may talk into the open microphone, now or in a moment.
                        self.end_speech(WAKE_FADE);
                    }
                    self.add_to_queue(cue, gain, asked_by);
                }
                Order::Stop { asked_by } => self.stop(asked_by),
                Order::Speak(speech) => self.speeches.push(speech),
                Order::FadeSpeech { id, length } => self
                    .speeches
                    .iter_mut()
                    .filter(|speech| speech.id == id)
                    .for_each(|speech| speech.fade_out(length)),
            }
        }
    }

    /// The place in the queue of the cue that may start now.
    fn find_next_cue(&self) -> Option<usize> {
        let speech = self.speeches.first().filter(|speech| speech.has_begun());
        if self.now < self.pause_until || speech.is_some_and(Speaking::is_fading) {
            return None;
        }

        let from_engine = self
            .waiting
            .iter()
            .position(|waiting| is_from_engine(waiting.cue));
        if from_engine.is_some() {
            return from_engine;
        }

        let oldest = self.waiting.first()?;
        let must_wait = speech.is_some_and(|speech| !speech.is_between_sentences())
            && self.now - oldest.since < LONGEST_SENTENCE_WAIT;
        (!must_wait).then_some(0)
    }

    /// `heard_at` is when the next sample will be heard. Returns false if no cue may start.
    fn start_next_cue(&mut self, heard_at: Duration) -> bool {
        let now = self.now;
        self.waiting.retain(|waiting| {
            !is_passing_remark(waiting.cue) || now - waiting.since <= STALE_AFTER
        });
        let Some(next) = self.find_next_cue() else {
            return false;
        };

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
            fade: None,
        });
        true
    }

    fn finish_cue_if_over(&mut self, heard_at: Duration) {
        let Some(playing) = self.playing.take_if(|playing| playing.is_over()) else {
            return;
        };

        let was_stopped = playing.fade.is_some();
        if was_stopped {
            return;
        }

        let was_audible = playing.position > 0;
        if was_audible {
            self.pause_until = self.now + PAUSE_BETWEEN_CUES;
        }
        self.report(Played {
            what: Heard::Cue {
                cue: playing.cue,
                asked_by: playing.asked_by,
            },
            start: playing.start,
            end: heard_at,
        });
    }

    fn next_speech_sample(&mut self, heard_at: Duration, heard_until: Duration) -> f32 {
        let is_free =
            self.playing.is_none() && self.waiting.is_empty() && self.now >= self.pause_until;
        let Some(speech) = self.speeches.first_mut() else {
            return 0.0;
        };
        if speech.is_over() {
            return 0.0;
        }
        if !speech.has_begun() {
            if !is_free || !speech.can_begin() {
                return 0.0;
            }
            self.speech_gain = 1.0;
        }

        self.speech_gain = match self.playing {
            Some(_) => (self.speech_gain - DUCK_PER_SAMPLE).max(DUCKED),
            None => (self.speech_gain + RISE_PER_SAMPLE).min(1.0),
        };
        speech.next_sample(heard_at, heard_until) * self.speech_gain
    }

    fn finish_speech_if_over(&mut self) {
        let Some(index) = self.speeches.iter().position(Speaking::is_over) else {
            return;
        };

        let speech = self.speeches.remove(index);
        if let Some((start, end)) = speech.times_if_complete() {
            self.report(Played {
                what: Heard::Speech(speech.id),
                start,
                end,
            });
        }
        // There is room for every speech that was admitted.
        let _ = self.retired.push(speech);
    }

    /// Fills `block` with the next samples. The first one will be heard at `block_start`.
    pub fn mix(&mut self, block: &mut [f32], block_start: Duration) {
        self.take_orders();
        for (index, sample) in block.iter_mut().enumerate() {
            let samples_before = (index + limiter::DELAY) as u64;
            let heard_at = block_start + duration_of(samples_before);
            let heard_until = block_start + duration_of(samples_before + 1);

            while self.playing.is_none()
                && !self.waiting.is_empty()
                && self.start_next_cue(heard_at)
            {
                // A silent cue is over before it has begun.
                self.finish_cue_if_over(heard_at);
            }

            let speech = self.next_speech_sample(heard_at, heard_until);
            let cue = self.playing.as_mut().map_or(0.0, Playing::next_sample);
            *sample = self.limiter.next(cue + speech);

            self.now += 1;
            self.finish_cue_if_over(heard_until);
            self.finish_speech_if_over();
        }
    }
}
