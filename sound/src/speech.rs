//! Speech on its way to the speaker: one end is filled by a voice, the other read by the mixer.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::thread;
use std::time::Duration;

use gruve_events::SpeechId;
use rtrb::{Consumer, Producer, RingBuffer};

use crate::SAMPLE_RATE;
use crate::fade::Fade;
use crate::resample::Resampler;

/// How far a voice may be ahead of what is heard.
const SECONDS_AHEAD: usize = 10;
const LOOK_AGAIN_AFTER: Duration = Duration::from_millis(10);
const NO_FADE: u64 = u64::MAX;

fn duration_of(samples: u64) -> Duration {
    Duration::from_secs_f64(samples as f64 / f64::from(SAMPLE_RATE))
}

pub enum Piece {
    Sample(f32),
    SentenceEnd,
    SpeechEnd,
}

/// Takes speech as it is synthesized. Dropping it without [`SpeechFeed::end`] means that the
/// voice failed: what is there is still heard, but not reported as complete.
pub struct SpeechFeed {
    pieces: Producer<Piece>,
    resampler: Resampler,
    given: u64,
    progress: Progress,
}

impl SpeechFeed {
    /// `rate` is the sample rate of the voice.
    pub(crate) fn new(
        id: SpeechId,
        rate: u32,
        place: Arc<()>,
        mixer: Weak<()>,
    ) -> (SpeechFeed, Speaking) {
        let (pieces, reader) = RingBuffer::new(SECONDS_AHEAD * SAMPLE_RATE as usize);
        let sent = Arc::new(AtomicU64::new(0));
        let is_complete = Arc::new(AtomicBool::new(false));
        let wanted_fade = Arc::new(AtomicU64::new(NO_FADE));
        let progress = Progress {
            sent: sent.clone(),
            is_complete: is_complete.clone(),
            speech: Arc::downgrade(&wanted_fade),
            mixer,
        };
        let speaking = Speaking {
            id,
            pieces: reader,
            sent,
            wanted_fade,
            _place: place,
            start: None,
            end: Duration::ZERO,
            fade: None,
            is_between_sentences: false,
            is_complete,
            is_over: false,
        };
        let feed = SpeechFeed {
            pieces,
            resampler: Resampler::new(rate, SAMPLE_RATE),
            given: 0,
            progress,
        };
        (feed, speaking)
    }

    pub fn progress(&self) -> Progress {
        self.progress.clone()
    }

    /// How much speech this feed has passed on, without what the last samples still wait for. After
    /// [`SpeechFeed::end_sentence`] that is all of it. When [`Progress::sent`] gets there, the next
    /// sample is the first one that is pushed from now on.
    pub fn given(&self) -> Duration {
        duration_of(self.given)
    }

    /// Also while the speaker takes nothing: what waits here is enough for the fade that somebody
    /// asked for, so the voice need not wait until it is heard.
    fn has_no_listener(&self) -> bool {
        let waiting = self.pieces.buffer().capacity() - self.pieces.slots();
        let is_enough = |fade: u64| self.pieces.is_full() || waiting as u64 >= fade;
        self.pieces.is_abandoned()
            || self.progress.is_over()
            || self.progress.wanted_fade().is_some_and(is_enough)
    }

    fn send(&mut self, piece: Piece) -> bool {
        while self.pieces.is_full() {
            if self.has_no_listener() {
                return false;
            }
            thread::sleep(LOOK_AGAIN_AFTER);
        }
        self.given += u64::from(matches!(piece, Piece::Sample(_)));
        self.pieces.push(piece).is_ok() && !self.has_no_listener()
    }

    /// Adds mono samples. Waits while the voice is far ahead. Returns false once nobody hears
    /// it any more, so that the voice can stop.
    pub fn push(&mut self, samples: &[f32]) -> bool {
        if self.has_no_listener() {
            return false;
        }
        let converted = self.resampler.convert(samples);
        converted
            .into_iter()
            .all(|sample| self.send(Piece::Sample(sample)))
    }

    fn finish_with(&mut self, mark: Piece) -> bool {
        let rest = self.resampler.finish();
        rest.into_iter()
            .all(|sample| self.send(Piece::Sample(sample)))
            && self.send(mark)
    }

    /// Marks the end of a sentence, where a cue of the assistant may come in. The voice should be
    /// silent there, or the cut can be heard.
    pub fn end_sentence(&mut self) -> bool {
        self.finish_with(Piece::SentenceEnd)
    }

    pub fn end(mut self) {
        self.finish_with(Piece::SpeechEnd);
    }
}

/// The speech that the mixer reads from.
pub struct Speaking {
    pub id: SpeechId,
    pieces: Consumer<Piece>,
    sent: Arc<AtomicU64>,
    /// The length of the shortest fade that anybody asked for, in samples. It does not go through the
    /// queue of the mixer, which can be full, and it stays, so that the voice sees it too.
    wanted_fade: Arc<AtomicU64>,
    /// Counted by [`Sound`](crate::Sound), which admits only so many at once.
    _place: Arc<()>,
    /// When its first sample was heard. `None` until it begins.
    start: Option<Duration>,
    /// When its last sample so far was heard.
    end: Duration,
    fade: Option<Fade>,
    is_between_sentences: bool,
    is_complete: Arc<AtomicBool>,
    is_over: bool,
}

impl Speaking {
    pub fn has_begun(&self) -> bool {
        self.start.is_some()
    }

    /// False if the voice has given nothing yet.
    pub fn can_begin(&mut self) -> bool {
        let voice_is_gone = self.pieces.is_abandoned();
        if self.pieces.is_empty() {
            self.is_over |= voice_is_gone;
            return false;
        }
        true
    }

    pub fn is_fading(&self) -> bool {
        self.fade.is_some()
    }

    /// True from the end of a sentence to the first sample of the next.
    pub fn is_between_sentences(&self) -> bool {
        self.is_between_sentences
    }

    pub fn is_over(&self) -> bool {
        self.is_over
    }

    /// The time of its first and last sample, if there were any and all were heard.
    pub fn times_if_complete(&self) -> Option<(Duration, Duration)> {
        let start = self
            .start
            .filter(|_| self.is_complete.load(Ordering::Relaxed))?;
        Some((start, self.end))
    }

    pub fn fade_out(&mut self, length: u64) {
        self.wanted_fade.fetch_min(length, Ordering::AcqRel);
        if self.has_begun() {
            self.fade.get_or_insert(Fade::over(length)).hurry(length);
        } else {
            self.is_over = true;
        }
    }

    /// Lets others ask for a fade for as long as the speech exists.
    pub fn fade_request(&self) -> FadeRequest {
        FadeRequest(Arc::downgrade(&self.wanted_fade))
    }

    pub fn fade_out_if_asked(&mut self) {
        let length = self.wanted_fade.load(Ordering::Acquire);
        if length != NO_FADE {
            self.fade_out(length);
        }
    }

    /// A mark counts as one silent sample, which gives a waiting cue its chance to start.
    pub fn next_sample(&mut self, heard_at: Duration, heard_until: Duration) -> f32 {
        let voice_is_gone = self.pieces.is_abandoned();
        let sample = match self.pieces.pop() {
            Ok(Piece::Sample(sample)) => {
                self.is_between_sentences = false;
                self.start.get_or_insert(heard_at);
                self.end = heard_until;
                self.sent.fetch_add(1, Ordering::Relaxed);
                sample
            }
            Ok(Piece::SentenceEnd) => {
                self.is_between_sentences = true;
                0.0
            }
            Ok(Piece::SpeechEnd) => {
                let is_complete = self.has_begun() && !self.is_fading();
                self.is_complete.store(is_complete, Ordering::Relaxed);
                self.is_over = true;
                0.0
            }
            // The voice is slower than the speech, or it has failed.
            Err(_) => {
                self.is_over = voice_is_gone;
                0.0
            }
        };

        let Some(fade) = &mut self.fade else {
            return sample;
        };
        let gain = fade.next_gain();
        self.is_over |= fade.is_over();
        sample * gain
    }
}

/// Asks for the end of a speech, from outside of the mixer.
pub struct FadeRequest(Weak<AtomicU64>);

impl FadeRequest {
    pub fn send(&self, length: u64) {
        if let Some(wanted) = self.0.upgrade() {
            wanted.fetch_min(length, Ordering::AcqRel);
        }
    }

    pub fn is_too_late(&self) -> bool {
        self.0.strong_count() == 0
    }
}

/// Tells how much of a speech has gone to the speaker, also after its feed has ended.
#[derive(Clone)]
pub struct Progress {
    sent: Arc<AtomicU64>,
    is_complete: Arc<AtomicBool>,
    /// The fade that is wanted. Goes with the [`Speaking`].
    speech: Weak<AtomicU64>,
    /// Goes when the mixer goes, even if that never took the speech.
    mixer: Weak<()>,
}

impl Progress {
    /// Without pauses. It stands still while the voice is late. It is ahead of the ear by the
    /// delay of the speaker, usually some hundredths of a second.
    pub fn sent(&self) -> Duration {
        duration_of(self.sent.load(Ordering::Relaxed))
    }

    /// Whether nothing more of the speech will be heard: it has ended or was stopped, the speaker is
    /// lost, or the speech was not admitted.
    pub fn is_over(&self) -> bool {
        self.speech.strong_count() == 0 || self.mixer.strong_count() == 0
    }

    /// Whether the speech has gone to the speaker up to its end. Then
    /// [`Sound::events`](crate::Sound::events) reports it as soon as the end is heard, however long
    /// that takes. Never true once the speaker is lost, or if the voice gave no sound at all.
    pub fn will_be_reported(&self) -> bool {
        self.is_complete.load(Ordering::Relaxed) && self.mixer.strong_count() > 0
    }

    fn wanted_fade(&self) -> Option<u64> {
        let length = self.speech.upgrade()?.load(Ordering::Acquire);
        (length != NO_FADE).then_some(length)
    }
}
