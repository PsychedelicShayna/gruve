//! The way of the sound to the viewports. Only one of them plays it, or the same words would come from several places.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use tokio::sync::Notify;

use super::{FRAME, Sentence};

/// What a viewport hears, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Sound {
    /// Something will be said soon.
    Comes,
    Begins(Sentence),
    Samples(Bytes),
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
/// The same as a number of messages. A viewport that lets this many wait is not there any more, whatever it looks like.
const MOST: usize = 2048;
/// How far the sound may be ahead of what is heard, so that a viewport never holds much of it either.
const AHEAD: Duration = Duration::from_secs(if cfg!(test) { 3600 } else { 8 });
const BYTES_PER_SECOND: f64 = 24_000.0 * 4.0;
/// Of the silence after a sentence, viewports play only so much, in seconds.
const PAUSE: f64 = 0.17;
/// How much of what has just been heard comes again when another viewport goes on, in seconds. Half a word twice is better
/// than half a word.
const AGAIN: f64 = 0.25;
/// Letters per second, to guess how long a sentence is going to be.
const PACE: f64 = 17.0;

/// What is on its way to one viewport. Unlike a channel, it can be emptied from this side.
#[derive(Debug, Default)]
pub struct Ear {
    waiting: Mutex<VecDeque<Sound>>,
    /// Something was put in, and something was taken out.
    filled: Notify,
    emptied: Notify,
    overrun: Notify,
}

impl Ear {
    fn waiting(&self) -> MutexGuard<'_, VecDeque<Sound>> {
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
        self.waiting().pop_front()
    }

    /// Waits until far too much is waiting here.
    pub async fn overrun(&self) {
        self.overrun.notified().await;
    }

    pub(super) fn put(&self, sound: Sound) {
        let mut waiting = self.waiting();
        if sound == Sound::Hush {
            // Who has asked for something still waits for the answer.
            waiting.retain(|sound| matches!(sound, Sound::Answer { .. }));
            self.emptied.notify_one();
        }
        if waiting.len() >= MOST * 2 {
            self.overrun.notify_one();
            return;
        }
        waiting.push_back(sound);
        self.filled.notify_one();
    }

    fn is_full(&self) -> bool {
        let size = |sound: &Sound| if let Sound::Samples(samples) = sound { samples.len() } else { 0 };
        let waiting = self.waiting();
        waiting.len() >= MOST || waiting.iter().map(size).sum::<usize>() + FRAME > WAITING
    }

    /// How much of what was said it has not even taken yet.
    fn untaken(&self) -> usize {
        self.waiting().iter().filter(|sound| is_said(sound)).count()
    }
}

/// Whether this is a part of a sentence.
fn is_said(sound: &Sound) -> bool {
    matches!(sound, Sound::Begins(_) | Sound::Samples(_) | Sound::Ends)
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
    /// What has been said and is not heard yet, each with the time when it will be. Another viewport can go on with it.
    unheard: VecDeque<(Instant, Sound)>,
    /// The sentence that is being heard, if its beginning is.
    playing: Option<Sentence>,
    /// How much of its sound has been heard, in seconds, without the piece that is being heard.
    heard: f64,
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

    /// Says a part of a sentence, and remembers it until it is heard. Without any viewport it is said to nobody, so that a
    /// page that is loaded again joins in where the voice would be.
    fn say(&mut self, sound: Sound) {
        self.forget();
        let now = Instant::now();
        let from = self.until.map_or(now, |until| until.max(now));
        match &sound {
            Sound::Samples(samples) => {
                let (long, quiet) = length(samples);
                self.until = Some(from + Duration::from_secs_f64(long));
                self.quiet = quiet.unwrap_or(self.quiet + long);
            }
            Sound::Ends => {
                self.drop_silence((self.quiet - PAUSE).max(0.0));
                self.quiet = 0.0;
            }
            _ => {}
        }
        self.unheard.push_back((self.until.unwrap_or(now), sound.clone()));
        self.put(sound);
    }

    /// Takes so many seconds, which nobody plays, from the end of the sentence.
    fn drop_silence(&mut self, mut quiet: f64) {
        self.until = self.until.and_then(|until| until.checked_sub(Duration::from_secs_f64(quiet)));
        for (at, sound) in self.unheard.iter_mut().rev() {
            let (Sound::Samples(samples), Some(until)) = (sound, self.until) else { break };
            let left = (length(samples).0 - quiet).max(0.0);
            quiet -= length(samples).0 - left;
            samples.truncate((left * BYTES_PER_SECOND / 4.0).round() as usize * 4);
            *at = until.min(*at);
        }
    }

    /// Forgets what has been heard by now.
    fn forget(&mut self) {
        let untaken = self.last().map_or(0, |ear| ear.untaken());
        while self.unheard.len() > untaken && self.unheard.front().is_some_and(|(at, _)| *at <= Instant::now()) {
            match self.unheard.pop_front() {
                Some((_, Sound::Begins(sentence))) => (self.playing, self.heard) = (Some(sentence), 0.0),
                Some((_, Sound::Samples(samples))) => self.heard += length(&samples).0,
                Some((_, Sound::Ends)) => self.playing = None,
                _ => {}
            }
        }
    }

    /// What someone else would have to hear to go on from here.
    fn rest(&mut self) -> Vec<Sound> {
        self.forget();
        let untaken = self.last().map_or(0, |ear| ear.untaken());
        if self.unheard.len() > untaken
            && let Some((until, Sound::Samples(samples))) = self.unheard.front_mut()
        {
            // An engine may send a whole sentence in one piece.
            let left = until.saturating_duration_since(Instant::now()).as_secs_f64();
            let over = (length(samples).0 - left - AGAIN).max(0.0);
            let cut = ((over * BYTES_PER_SECOND) as usize / 4 * 4).min(samples.len());
            *samples = samples.slice(cut..);
            self.heard += cut as f64 / BYTES_PER_SECOND;
        }
        let rest: Vec<Sound> = self.unheard.drain(..).map(|(_, sound)| sound).collect();
        let playing = self.playing.take().map(|sentence| Sound::Begins(from_here(sentence, self.heard, &rest)));
        playing.into_iter().chain(rest).collect()
    }

    /// Ends `count` sentences.
    fn end(&mut self, count: usize) {
        self.coming = self.coming.saturating_sub(count);
        self.say(Sound::Ends);
        if self.coming == 0 {
            self.put(Sound::Silent);
        }
    }

    /// Lets the last viewport go on with what another one has not heard.
    fn go_on(&mut self, rest: Vec<Sound>) {
        (self.until, self.quiet) = (None, 0.0);
        if self.coming > 0 || !rest.is_empty() {
            self.put(Sound::Comes);
            rest.into_iter().for_each(|sound| self.say(sound));
            if self.coming == 0 {
                self.put(Sound::Silent);
            }
        }
    }
}

/// What is left of a sentence of which so much has been heard, so that its words go on where its sound does.
fn from_here(sentence: Sentence, heard: f64, rest: &[Sound]) -> Sentence {
    let letters = (sentence.to - sentence.from) as f64;
    let own = rest.iter().take_while(|sound| matches!(sound, Sound::Samples(_)));
    let known =
        heard + own.clone().map(|sound| if let Sound::Samples(s) = sound { length(s).0 } else { 0.0 }).sum::<f64>();
    let whole = rest.get(own.count()) == Some(&Sound::Ends);
    let long = if whole { known } else { known.max(letters / PACE) };
    let from = sentence.from + (letters * heard / long.max(f64::MIN_POSITIVE)) as usize;
    Sentence { from: from.min(sentence.to), ..sentence }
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
        let all = Listeners {
            ears: vec![],
            ahead,
            until: None,
            quiet: 0.0,
            unheard: VecDeque::new(),
            playing: None,
            heard: 0.0,
            coming: 0,
            round: 0,
        };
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
        if all.round == round {
            all.say(sound);
        }
    }

    /// Ends a sentence.
    pub fn end(&self, round: u64) {
        let mut all = self.all();
        if all.round == round {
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
        (all.until, all.quiet, all.coming, all.playing) = (None, 0.0, 0, None);
        all.unheard.clear();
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
        let rest = all.rest();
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
            let rest = all.rest();
            all.go_on(rest);
        }
    }

    /// Another viewport goes on where this one was when it went away.
    pub fn leave(&self, ear: &Arc<Ear>) {
        let mut all = self.all();
        let spoke = all.last().is_some_and(|last| Arc::ptr_eq(&last, ear));
        let rest = if spoke { all.rest() } else { vec![] };
        all.ears.retain(|other| !std::ptr::eq(other.as_ptr(), Arc::as_ptr(ear)));
        if spoke {
            all.go_on(rest);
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
                (all.last(), ahead.saturating_sub(all.ahead))
            };
            if let Some(ear) = ear.filter(|ear| ear.is_full()) {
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
        Sound::Samples(0.5_f32.to_le_bytes().repeat((long * 24_000.0) as usize).into())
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
        ears.send(round, Sound::Samples(vec![0; 96_000 * 5].into()));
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
            ears.send(round, Sound::Samples(vec![0; FRAME - 4].into()));
            bytes += FRAME - 4;
        }
        assert!(bytes <= WAITING, "{bytes}");
    }

    fn words(text: &str) -> Sentence {
        Sentence { line: "l".into(), from: 0, to: text.len(), text: text.into() }
    }

    fn all_of(ear: &Ear) -> Vec<Sound> {
        std::iter::from_fn(|| ear.take()).collect()
    }

    #[test]
    fn what_a_viewport_took_but_did_not_play_is_said_by_the_next_one() {
        for leaves in [true, false] {
            let (ears, one, two) = (Ears::default(), Arc::new(Ear::default()), Arc::new(Ear::default()));
            ears.stand_by(&one);
            let round = ears.expect();
            ears.send(round, Sound::Begins(words("Four seconds.")));
            for _ in 0..4 {
                ears.send(round, seconds(1.0));
            }
            ears.end(round);
            // It has taken all of it, and the first piece is being heard.
            assert_eq!(all_of(&one).len(), 8);
            std::thread::sleep(Duration::from_millis(1100));
            if leaves {
                ears.leave(&one)
            } else {
                ears.listen(&two, true)
            }
            ears.stand_by(&two);
            // The words go on where the sound does.
            let begins = Sound::Begins(Sentence { from: 3, ..words("Four seconds.") });
            let rest = [seconds(1.0), seconds(1.0), seconds(1.0)];
            let right = [vec![Sound::Comes, begins], rest.to_vec(), vec![Sound::Ends, Sound::Silent]].concat();
            assert_eq!(all_of(&two), right, "leaves: {leaves}");
            let left = ears.all().until.unwrap().saturating_duration_since(Instant::now());
            assert!((2.8..3.1).contains(&left.as_secs_f64()), "{left:?}");
        }
    }

    #[test]
    fn a_sentence_that_came_in_one_piece_is_not_said_all_over_again() {
        let (ears, one, two) = (Ears::default(), Arc::new(Ear::default()), Arc::new(Ear::default()));
        ears.stand_by(&one);
        let round = ears.expect();
        ears.send(round, Sound::Begins(words("Two whole seconds.")));
        ears.send(round, seconds(2.0));
        all_of(&one);
        std::thread::sleep(Duration::from_millis(1250));
        ears.listen(&two, true);
        let [Sound::Comes, Sound::Begins(sentence), Sound::Samples(samples)] = &all_of(&two)[..] else { panic!() };
        // A quarter of a second comes twice, and the words match the sound.
        let left = length(samples).0;
        assert!((0.8..=1.0).contains(&left), "{left}");
        assert!((9..=10).contains(&sentence.from), "{}", sentence.from);
        // Silence at its end that nobody plays does not count, and the next sentence is where the page has it.
        let (ears, one, two) = (Ears::default(), Arc::new(Ear::default()), Arc::new(Ear::default()));
        ears.stand_by(&one);
        let round = ears.expect();
        ears.expect();
        let Sound::Samples(loud) = seconds(0.4) else { panic!() };
        ears.send(round, Sound::Begins(words("Loud, then nothing.")));
        ears.send(round, Sound::Samples([&loud[..], &vec![0; 96_000]].concat().into()));
        ears.end(round);
        ears.send(round, Sound::Begins(words("The second one.")));
        ears.send(round, seconds(1.5));
        ears.end(round);
        all_of(&one);
        std::thread::sleep(Duration::from_millis(1250));
        ears.listen(&two, true);
        let [Sound::Comes, Sound::Begins(sentence), Sound::Samples(samples), Sound::Ends, ..] = &all_of(&two)[..]
        else {
            panic!()
        };
        assert!(sentence.text == "The second one." && (3..=6).contains(&sentence.from), "{sentence:?}");
        let left = length(samples).0;
        assert!((0.95..=1.1).contains(&left), "{left}");
        // One that has not even taken it gets all of it, however late it is.
        let two = Arc::new(Ear::default());
        let (ears, one) = (Ears::default(), Arc::new(Ear::default()));
        ears.stand_by(&one);
        let round = ears.expect();
        ears.send(round, Sound::Begins(words("Short.")));
        ears.send(round, seconds(0.5));
        std::thread::sleep(Duration::from_millis(400));
        ears.listen(&two, true);
        assert_eq!(all_of(&two), [Sound::Comes, Sound::Begins(words("Short.")), seconds(0.5)]);
    }

    #[test]
    fn a_page_that_is_loaded_again_learns_which_sentence_it_hears() {
        let (ears, ear) = (Ears::default(), Arc::new(Ear::default()));
        ears.stand_by(&ear);
        let round = ears.expect();
        ears.send(round, Sound::Begins(words("Long.")));
        ears.send(round, seconds(0.001));
        all_of(&ear);
        ears.leave(&ear);
        std::thread::sleep(Duration::from_millis(10));
        // Nobody is there for a moment, and what is said then is over when the page is back.
        ears.send(round, seconds(0.001));
        std::thread::sleep(Duration::from_millis(10));
        let again = Arc::new(Ear::default());
        ears.stand_by(&again);
        ears.send(round, seconds(0.5));
        ears.end(round);
        let right = [Sound::Comes, Sound::Begins(words("Long.")), seconds(0.5), Sound::Ends, Sound::Silent];
        assert_eq!(all_of(&again), right);
        // And one that comes after everything was heard has nothing to say.
        std::thread::sleep(Duration::from_millis(600));
        ears.leave(&again);
        let late = Arc::new(Ear::default());
        ears.stand_by(&late);
        assert_eq!(all_of(&late), []);
    }

    #[tokio::test]
    async fn a_viewport_that_takes_nothing_is_given_up() {
        let ear = Ear::default();
        for _ in 0..MOST {
            ear.put(Sound::Answer { goes_on: true });
        }
        assert!(ear.is_full());
        assert!(tokio::time::timeout(Duration::from_millis(20), ear.overrun()).await.is_err());
        for _ in 0..MOST * 9 {
            ear.put(Sound::Answer { goes_on: true });
        }
        ear.overrun().await;
        assert!(all_of(&ear).len() <= MOST * 2);
    }
}
