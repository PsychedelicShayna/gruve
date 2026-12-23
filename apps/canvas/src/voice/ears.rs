//! The way of the sound to the viewports. Only one of them plays it, or the same words would come from several places.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use tokio::sync::Notify;

use super::{FRAME, Sentence};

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
    /// What the viewport asked for has been dealt with, and whether the voice goes on after that. Until then it is quiet
    /// by itself, and this comes in order with the sound, so it knows what was said before.
    Answer {
        goes_on: bool,
    },
}

/// How much may wait for a viewport that takes nothing, in bytes. It gets more once it has taken some of it.
const WAITING: usize = 2 * FRAME;
/// How far the sound may be ahead of what is heard, so that a viewport never holds much of it either. When the voice moves
/// to another viewport, this much is lost at most.
const AHEAD: Duration = Duration::from_secs(if cfg!(test) { 3600 } else { 8 });
const BYTES_PER_SECOND: f64 = 24_000.0 * 4.0;
/// Of the silence after a sentence, viewports play only so much, in seconds.
const PAUSE: f64 = 0.17;

/// What is on its way to one viewport. Unlike a channel, it can be emptied from this side.
#[derive(Debug, Default)]
pub struct Ear {
    waiting: Mutex<Waiting>,
    /// Something was put in, and something was taken out.
    filled: Notify,
    emptied: Notify,
}

#[derive(Debug, Default)]
struct Waiting {
    sounds: VecDeque<Sound>,
    /// The sentence of which the viewport has the beginning and not the end.
    playing: Option<Sentence>,
}

impl Ear {
    fn waiting(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The next sound. Dropped halfway by `select!`, this loses nothing.
    pub async fn next(&self) -> Sound {
        loop {
            if let Some(sound) = self.take() {
                self.emptied.notify_one();
                return sound;
            }
            self.filled.notified().await;
        }
    }

    fn take(&self) -> Option<Sound> {
        let mut waiting = self.waiting();
        let sound = waiting.sounds.pop_front()?;
        match &sound {
            Sound::Begins(sentence) => waiting.playing = Some(sentence.clone()),
            Sound::Ends | Sound::Hush => waiting.playing = None,
            _ => {}
        }
        Some(sound)
    }

    pub(super) fn put(&self, sound: Sound) {
        let mut waiting = self.waiting();
        if sound == Sound::Hush {
            // Who has asked for something still waits for the answer.
            waiting.sounds.retain(|sound| matches!(sound, Sound::Answer { .. }));
            self.emptied.notify_one();
        }
        waiting.sounds.push_back(sound);
        self.filled.notify_one();
    }

    fn is_full(&self) -> bool {
        let size = |sound: &Sound| if let Sound::Samples(samples) = sound { samples.len() } else { 0 };
        self.waiting().sounds.iter().map(size).sum::<usize>() + FRAME > WAITING
    }

    /// What someone else would have to hear to go on from here.
    fn rest(&self) -> Vec<Sound> {
        let waiting = self.waiting();
        let hushed = waiting.sounds.contains(&Sound::Hush);
        let playing = waiting.playing.clone().filter(|_| !hushed).map(Sound::Begins);
        let sound = |sound: &&Sound| matches!(sound, Sound::Begins(_) | Sound::Samples(_) | Sound::Ends);
        playing.into_iter().chain(waiting.sounds.iter().filter(sound).cloned()).collect()
    }
}

/// The viewports that can play sound. The last one does.
#[derive(Clone)]
pub struct Ears(Arc<Mutex<Listeners>>);

struct Listeners {
    /// A viewport that goes away drops its ear, and then it is not listening any more.
    ears: Vec<Weak<Ear>>,
    ahead: Duration,
    /// Until when the last one is busy with what it was given, if it plays all of it.
    until: Option<Instant>,
    /// How long it has been silent at the end of that, in seconds.
    quiet: f64,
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

    /// Ends `count` sentences.
    fn end(&mut self, count: usize) {
        self.coming = self.coming.saturating_sub(count);
        self.put(Sound::Ends);
        if self.coming == 0 {
            self.put(Sound::Silent);
        }
    }

    /// Lets the last viewport go on with what another one has not heard.
    fn go_on(&mut self, rest: Vec<Sound>) {
        if self.coming > 0 || !rest.is_empty() {
            self.put(Sound::Comes);
            rest.into_iter().for_each(|sound| self.put(sound));
            if self.coming == 0 {
                self.put(Sound::Silent);
            }
        }
    }
}

/// How long the sound is, and how long it is silent at its end, or `None` if it is silent all the time.
fn length(samples: &[u8]) -> (f64, Option<f64>) {
    let quiet = samples.as_chunks().0.iter().rev().position(|sample| f32::from_le_bytes(*sample).abs() > 0.01);
    (samples.len() as f64 / BYTES_PER_SECOND, quiet.map(|count| count as f64 * 4.0 / BYTES_PER_SECOND))
}

impl Default for Ears {
    fn default() -> Self {
        Self::with(AHEAD)
    }
}

impl Ears {
    fn with(ahead: Duration) -> Self {
        let all = Listeners { ears: vec![], ahead, until: None, quiet: 0.0, coming: 0, round: 0 };
        Self(Arc::new(Mutex::new(all)))
    }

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

    /// Whether something is being said, or going to be.
    pub fn busy(&self) -> bool {
        let all = self.all();
        all.coming > 0 || all.until.is_some_and(|until| until > Instant::now())
    }

    pub fn send(&self, round: u64, sound: Sound) {
        let mut all = self.all();
        if all.round != round {
            return;
        }
        if let Sound::Samples(samples) = &sound {
            let from = all.until.map_or_else(Instant::now, |until| until.max(Instant::now()));
            let (long, quiet) = length(samples);
            all.until = Some(from + Duration::from_secs_f64(long));
            all.quiet = quiet.unwrap_or(all.quiet + long);
        }
        all.put(sound);
    }

    /// Ends a sentence.
    pub fn end(&self, round: u64) {
        let mut all = self.all();
        if all.round == round {
            let unheard = Duration::from_secs_f64((all.quiet - PAUSE).max(0.0));
            all.until = all.until.and_then(|until| until.checked_sub(unheard));
            all.quiet = 0.0;
            all.end(1);
        }
    }

    /// Ends sentences of a round that will not be said.
    pub fn give_up(&self, round: u64, count: usize) {
        let mut all = self.all();
        if all.round == round && count > 0 {
            all.end(count);
        }
    }

    pub fn hush(&self) {
        let mut all = self.all();
        (all.until, all.quiet, all.coming) = (None, 0.0, 0);
        all.round += 1;
        all.put(Sound::Hush);
    }

    /// Lets a viewport hear the voice if it `takes` it, or if nobody would miss words by that.
    pub fn listen(&self, ear: &Arc<Ear>, takes: bool) {
        let busy = self.busy();
        let mut all = self.all();
        let last = all.last();
        if last.as_ref().is_some_and(|last| Arc::ptr_eq(last, ear)) || (last.is_some() && !takes && busy) {
            return;
        }
        let rest = last.map_or_else(Vec::new, |last| last.rest());
        // Whatever the other one was still playing would go on beside the new one.
        all.put(Sound::Hush);
        all.ears.retain(|other| !std::ptr::eq(other.as_ptr(), Arc::as_ptr(ear)));
        all.ears.push(Arc::downgrade(ear));
        all.go_on(rest);
    }

    /// Lets a viewport hear the voice once those that were there before are gone.
    pub fn stand_by(&self, ear: &Arc<Ear>) {
        let mut all = self.all();
        let alone = all.last().is_none();
        all.ears.insert(0, Arc::downgrade(ear));
        if alone {
            all.go_on(vec![]);
        }
    }

    /// Another viewport goes on where this one was when it went away.
    pub fn leave(&self, ear: &Arc<Ear>) {
        let mut all = self.all();
        let spoke = all.last().is_some_and(|last| Arc::ptr_eq(&last, ear));
        all.ears.retain(|other| !std::ptr::eq(other.as_ptr(), Arc::as_ptr(ear)));
        if spoke {
            all.go_on(ear.rest());
        }
    }

    /// Waits until the viewport can take more.
    pub async fn room(&self) {
        // The voice may move on to another viewport meanwhile, or be told to be silent.
        const LOOK: Duration = Duration::from_millis(200);
        loop {
            let (ear, early) = {
                let mut all = self.all();
                let ahead = all.until.map_or(Duration::ZERO, |until| until.saturating_duration_since(Instant::now()));
                let Some(ear) = all.last() else { return };
                (ear, ahead.saturating_sub(all.ahead))
            };
            if ear.is_full() {
                let _ = tokio::time::timeout(LOOK, ear.emptied.notified()).await;
            } else if !early.is_zero() {
                tokio::time::sleep(early.min(LOOK)).await;
            } else {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seconds(long: f64) -> Sound {
        Sound::Samples(0.5_f32.to_le_bytes().repeat((long * 24_000.0) as usize))
    }

    #[tokio::test]
    async fn the_sound_is_never_far_ahead_of_what_is_heard() {
        let ears = Ears::with(Duration::from_millis(300));
        let ear = Arc::new(Ear::default());
        ears.stand_by(&ear);
        let round = ears.expect();
        let began = Instant::now();
        for _ in 0..8 {
            ears.room().await;
            ears.send(round, seconds(0.1));
            // It takes everything at once, and still cannot get more.
            while ear.take().is_some() {}
        }
        assert!((350..700).contains(&began.elapsed().as_millis()), "{:?}", began.elapsed());
        // Silence at the end does not count, because it is not played.
        ears.send(round, Sound::Samples(vec![0; 96_000 * 5]));
        ears.end(round);
        assert!(ears.all().until.unwrap() < Instant::now() + Duration::from_secs(1));
    }

    #[test]
    fn what_waits_has_a_limit() {
        let (ears, ear) = (Ears::default(), Arc::new(Ear::default()));
        ears.stand_by(&ear);
        let round = ears.expect();
        let mut bytes = 0;
        while !ear.is_full() {
            ears.send(round, Sound::Samples(vec![0; FRAME - 4]));
            bytes += FRAME - 4;
        }
        assert!(bytes <= WAITING, "{bytes}");
    }
}
