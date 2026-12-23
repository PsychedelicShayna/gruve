//! The way of the sound to the viewports. Only one of them plays it, or the same words would come from several places.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tokio::sync::Notify;

use super::Sentence;

/// What a viewport hears, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Sound {
    /// Something will be said soon.
    Comes,
    Begins(Sentence),
    Samples(Vec<u8>),
    Ends,
    /// Nothing more will be said for now.
    Silent,
    /// Falls silent at once and forgets what has not been played.
    Hush,
}

/// Samples that may wait for a viewport, in bytes. It gets more once it has taken some of them.
const WAITING: usize = 1 << 20;
const BYTES_PER_SECOND: f64 = 24_000.0 * 4.0;

/// What is on its way to one viewport. Unlike a channel, it can be emptied from this side.
#[derive(Default)]
pub struct Ear {
    sounds: Mutex<VecDeque<Sound>>,
    /// Something was put in, and something was taken out.
    filled: Notify,
    emptied: Notify,
}

impl Ear {
    fn sounds(&self) -> MutexGuard<'_, VecDeque<Sound>> {
        self.sounds.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The next sound. Dropped halfway by `select!`, this loses nothing.
    pub async fn next(&self) -> Sound {
        loop {
            if let Some(sound) = self.sounds().pop_front() {
                self.emptied.notify_one();
                return sound;
            }
            self.filled.notified().await;
        }
    }

    fn put(&self, sound: Sound) {
        let mut sounds = self.sounds();
        if sound == Sound::Hush {
            sounds.clear();
            self.emptied.notify_one();
        }
        sounds.push_back(sound);
        self.filled.notify_one();
    }

    fn is_full(&self) -> bool {
        let size = |sound: &Sound| if let Sound::Samples(samples) = sound { samples.len() } else { 0 };
        self.sounds().iter().map(size).sum::<usize>() > WAITING
    }
}

/// The viewports that can play sound. The last one does.
#[derive(Clone, Default)]
pub struct Ears(Arc<Mutex<Listeners>>);

#[derive(Default)]
struct Listeners {
    /// A viewport that goes away drops its ear, and then it is not listening any more.
    ears: Vec<std::sync::Weak<Ear>>,
    /// Until when the last one is busy with what it was given, if it plays all of it.
    until: Option<Instant>,
    /// Sentences that are not at their end yet.
    coming: usize,
    /// Counts the times it had to be silent at once. What was meant for before is not heard any more.
    round: u64,
}

impl Listeners {
    fn last(&mut self) -> Option<Arc<Ear>> {
        self.ears.retain(|ear| ear.strong_count() > 0);
        self.ears.last()?.upgrade()
    }

    fn put(&mut self, sound: Sound) {
        if let Some(ear) = self.last() {
            ear.put(sound);
        }
    }

    fn end(&mut self, coming: usize) {
        self.put(Sound::Ends);
        self.coming = coming;
        if coming == 0 {
            self.put(Sound::Silent);
        }
    }
}

impl Ears {
    fn all(&self) -> MutexGuard<'_, Listeners> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Tells the viewport that a sentence is going to be said, so that it can be stopped before it is heard. Returns the
    /// round it belongs to.
    pub fn expect(&self) -> u64 {
        let mut all = self.all();
        all.coming += 1;
        if all.coming == 1 {
            all.put(Sound::Comes);
        }
        all.round
    }

    /// Whether anyone still wants to hear what belongs to a round.
    pub fn want(&self, round: u64) -> bool {
        self.all().round == round
    }

    pub fn send(&self, round: u64, sound: Sound) {
        let mut all = self.all();
        if all.round != round {
            return;
        }
        if let Sound::Samples(samples) = &sound {
            let from = all.until.map_or_else(Instant::now, |until| until.max(Instant::now()));
            all.until = Some(from + Duration::from_secs_f64(samples.len() as f64 / BYTES_PER_SECOND));
        }
        all.put(sound);
    }

    /// Ends a sentence.
    pub fn end(&self, round: u64) {
        let mut all = self.all();
        if all.round == round {
            let coming = all.coming.saturating_sub(1);
            all.end(coming);
        }
    }

    /// Ends all sentences there were going to be.
    pub fn give_up(&self) {
        self.all().end(0);
    }

    pub fn hush(&self) {
        let mut all = self.all();
        (all.until, all.coming) = (None, 0);
        all.round += 1;
        all.put(Sound::Hush);
    }

    /// Lets a viewport hear the voice if it `takes` it, or if nobody would miss words by that.
    pub fn listen(&self, ear: &Arc<Ear>, takes: bool) {
        let mut all = self.all();
        let last = all.last();
        if last.as_ref().is_some_and(|last| Arc::ptr_eq(last, ear)) {
            return;
        }
        let silent = all.coming == 0 && all.until.is_none_or(|until| until <= Instant::now());
        if last.is_some() && !takes && !silent {
            return;
        }
        // Whatever the other one was still playing would go on beside the new one.
        all.put(Sound::Hush);
        all.ears.retain(|other| !std::ptr::eq(other.as_ptr(), Arc::as_ptr(ear)));
        all.ears.push(Arc::downgrade(ear));
        if all.coming > 0 {
            all.put(Sound::Comes);
        }
    }

    /// Lets a viewport hear the voice once those that were there before are gone.
    pub fn stand_by(&self, ear: &Arc<Ear>) {
        let mut all = self.all();
        let alone = all.last().is_none();
        all.ears.insert(0, Arc::downgrade(ear));
        if alone && all.coming > 0 {
            all.put(Sound::Comes);
        }
    }

    /// Waits until the viewport can take more.
    pub async fn room(&self) {
        loop {
            let Some(ear) = self.all().last() else { return };
            if !ear.is_full() {
                return;
            }
            // The voice may move on to another viewport meanwhile, or this one may go away.
            let _ = tokio::time::timeout(Duration::from_millis(200), ear.emptied.notified()).await;
        }
    }
}
