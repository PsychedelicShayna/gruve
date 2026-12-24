//! One speech at a time: from the text to the speaker, and back to what was heard of it.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use gruve_events::{Event, Problem, SpeechId};
use gruve_sound::{Heard, Played, Progress, Sound, SpeechFeed};

use crate::{Voice, split_into_sentences};

const FADE_MS: u16 = 30;
const LOOK_EVERY: Duration = Duration::from_millis(20);
/// A long sentence is told again after this time, as long as it goes on.
const TELL_AGAIN_AFTER: Duration = Duration::from_secs(1);

/// Why a speech has ended too early can be known a little later than that it has.
const LONGEST_WAIT_FOR_REASON: Duration = Duration::from_secs(1);

/// How many speeches there were, in all mouths. The end of one can be reported when another mouth
/// already speaks through the same speaker, so no two may have the same number there.
static SPEECHES: AtomicU32 = AtomicU32::new(0);

type Tell = dyn Fn(u64, Event) + Send + Sync;

/// Reads texts aloud, one at a time.
///
/// It tells `voice.first`, `voice.sentence` and `voice.ended` or `voice.failed`, each with the
/// number of the event that asked for the speech. Nothing is told any more about a speech that was
/// stopped or that another one has replaced.
pub struct Mouth {
    sound: Arc<Sound>,
    usual: SharedVoice,
    local: SharedVoice,
    current: Arc<Current>,
}

impl Mouth {
    /// `local` takes over when `usual` fails, so it should need no network. Without a `usual` one it
    /// says everything.
    ///
    /// `tell` gets the number that came with the speech, and what has happened. It must not call
    /// the mouth itself, and it should return at once.
    pub fn new(
        sound: Arc<Sound>,
        usual: Option<Box<dyn Voice>>,
        local: Box<dyn Voice>,
        tell: impl Fn(u64, Event) + Send + Sync + 'static,
    ) -> Mouth {
        let local = SharedVoice::new(local);
        Mouth {
            sound,
            usual: usual.map_or_else(|| local.clone(), SharedVoice::new),
            local,
            current: Arc::new(Current {
                speech: Mutex::new(None),
                tell: Box::new(tell),
            }),
        }
    }

    /// Reads the text aloud, beginning with sentence `from`, counted from 1. Whatever was being
    /// said fades out. `with_local` takes the voice of this computer. `asked_by` comes back with
    /// everything that is told.
    pub fn speak(
        &mut self,
        asked_by: u64,
        speech: SpeechId,
        text: &str,
        with_local: bool,
        from: u16,
    ) {
        self.fade_out();
        // A speech that is resumed keeps its number, but for the mixer it is a new one.
        let number = SpeechId(SPEECHES.fetch_add(1, Ordering::Relaxed));
        *self.current.lock() = Some(number);

        let voice = if with_local { &self.local } else { &self.usual }.clone();
        let feed = self.sound.speech(number, voice.rate);
        let sentences = split_into_sentences(text);
        let shared = Arc::new(Mutex::new(Synthesized::default()));
        let watch = Watch {
            number,
            speech,
            asked_by,
            of: count(sentences.len()),
            current: self.current.clone(),
            progress: feed.progress(),
            played: self.sound.events(),
            synthesized: shared.clone(),
        };
        let current = self.current.clone();
        thread::spawn(move || watch.run());
        thread::spawn(move || {
            let is_wanted = || *current.lock() == Some(number);
            let end = synthesize(&voice, &sentences, from, feed, &shared, is_wanted);
            lock(&shared).end = Some(end);
        });
    }

    /// Fades out quickly. To go on, `speak` begins again with the interrupted sentence.
    pub fn stop(&mut self) {
        self.fade_out();
    }

    fn fade_out(&self) {
        // Whoever holds the lock tells something. After this, nobody does.
        if let Some(number) = self.current.lock().take() {
            self.sound.fade_speech(number, FADE_MS);
        }
    }
}

impl Drop for Mouth {
    fn drop(&mut self) {
        self.fade_out();
    }
}

/// A panic in another thread leaves nothing half done here.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn count(number: usize) -> u16 {
    u16::try_from(number).unwrap_or(u16::MAX)
}

#[derive(Clone)]
struct SharedVoice {
    rate: u32,
    voice: Arc<Mutex<Box<dyn Voice>>>,
}

impl SharedVoice {
    fn new(voice: Box<dyn Voice>) -> SharedVoice {
        SharedVoice {
            rate: voice.rate(),
            voice: Arc::new(Mutex::new(voice)),
        }
    }
}

struct Current {
    /// The number that the mixer knows it by.
    speech: Mutex<Option<SpeechId>>,
    tell: Box<Tell>,
}

impl Current {
    fn lock(&self) -> MutexGuard<'_, Option<SpeechId>> {
        lock(&self.speech)
    }
}

/// What the voice has given so far.
#[derive(Default)]
struct Synthesized {
    /// Each sentence, counted from 1, and how much of the speech lies before it.
    begins: Vec<(u16, Duration)>,
    end: Option<End>,
}

#[derive(Clone, Copy)]
enum End {
    Complete,
    /// The rest is missing. What was given before is still heard.
    Failed {
        problem: Problem,
        given: Duration,
    },
    /// Nobody can hear it any more.
    Unheard,
}

fn synthesize(
    voice: &SharedVoice,
    sentences: &[String],
    from: u16,
    mut feed: SpeechFeed,
    synthesized: &Mutex<Synthesized>,
    is_wanted: impl Fn() -> bool,
) -> End {
    let fail = |problem, given| End::Failed { problem, given };
    // An earlier speech lets go of it as soon as it has faded out.
    let mut voice = lock(&voice.voice);

    let skipped = usize::from(from).saturating_sub(1);
    for (place, sentence) in sentences.iter().enumerate().skip(skipped) {
        if !is_wanted() || !feed.push(&[]) {
            // It was silenced while it waited, here or by another part of GRUVE, or the speaker is
            // gone. So no voice needs to begin.
            return End::Unheard;
        }
        let before = feed.given();
        lock(synthesized).begins.push((count(place + 1), before));
        let mut is_heard = true;
        let said = voice.say(sentence, &mut |samples| {
            is_heard = is_heard && feed.push(samples);
            is_heard
        });
        // Also after a failure, so that all of what is there can be heard.
        is_heard = is_heard && feed.end_sentence();
        if !is_heard {
            return End::Unheard;
        }
        if let Err(problem) = said {
            return fail(problem, feed.given());
        }
        if feed.given() == before {
            // It would be missing, and nobody would know.
            return fail(Problem::Voice, before);
        }
    }

    if feed.given().is_zero() {
        // Nobody would ever hear its end.
        return fail(Problem::Voice, Duration::ZERO);
    }
    feed.end();
    End::Complete
}

/// Follows one speech until it is over.
struct Watch {
    number: SpeechId,
    speech: SpeechId,
    asked_by: u64,
    of: u16,
    current: Arc<Current>,
    progress: Progress,
    played: Receiver<Played>,
    synthesized: Arc<Mutex<Synthesized>>,
}

impl Watch {
    fn run(self) {
        let mut told_first = false;
        let mut told: Option<(u16, Instant, Duration)> = None;
        let mut over_since: Option<Instant> = None;

        loop {
            // In this order: what has ended by now has also begun by now.
            let has_ended = self.has_ended();
            let is_over = self.progress.is_over();
            let sent = self.progress.sent();
            let (begun, end) = {
                let synthesized = lock(&self.synthesized);
                let begins = synthesized.begins.iter();
                let begun = begins.filter(|(_, before)| *before < sent);
                let begun: Vec<_> = begun.map(|(index, _)| *index).collect();
                (begun, synthesized.end)
            };

            if !sent.is_zero() && !told_first {
                told_first = true;
                if !self.tell(Event::VoiceFirst {
                    speech: self.speech,
                }) {
                    return;
                }
            }
            for index in begun {
                let is_due = match told {
                    None => true,
                    Some((last, at, then)) => {
                        let is_long = at.elapsed() >= TELL_AGAIN_AFTER && sent > then;
                        index > last || index == last && is_long && !is_over
                    }
                };
                if is_due {
                    told = Some((index, Instant::now(), sent));
                    if !self.tell_sentence(index) {
                        return;
                    }
                }
            }

            match end {
                Some(End::Failed { problem, given }) if sent >= given => {
                    return self.tell_failed(problem, told.map(|it| it.0), sent);
                }
                _ if has_ended => {
                    self.tell_last(Event::VoiceEnded {
                        speech: self.speech,
                    });
                    return;
                }
                _ if is_over && !self.progress.will_be_reported() => {
                    // The speaker was lost, or another part of GRUVE has silenced it.
                    let since = over_since.get_or_insert_with(Instant::now);
                    if since.elapsed() >= LONGEST_WAIT_FOR_REASON {
                        return self.tell_failed(Problem::Voice, told.map(|it| it.0), sent);
                    }
                }
                _ => {}
            }
            if !self.is_current() {
                return;
            }
            thread::sleep(LOOK_EVERY);
        }
    }

    fn has_ended(&self) -> bool {
        let mut played = self.played.try_iter();
        played.any(|it| matches!(it.what, Heard::Speech(number) if number == self.number))
    }

    fn is_current(&self) -> bool {
        *self.current.lock() == Some(self.number)
    }

    /// Returns false if the speech is not wanted any more, and then nothing was told.
    fn tell(&self, event: Event) -> bool {
        let current = self.current.lock();
        let is_current = *current == Some(self.number);
        if is_current {
            (self.current.tell)(self.asked_by, event);
        }
        is_current
    }

    /// The same for the last thing that is told about it.
    fn tell_last(&self, event: Event) {
        let mut current = self.current.lock();
        if *current == Some(self.number) {
            *current = None;
            (self.current.tell)(self.asked_by, event);
        }
    }

    fn tell_sentence(&self, index: u16) -> bool {
        self.tell(Event::VoiceSentence {
            speech: self.speech,
            index,
            of: self.of,
        })
    }

    /// Whoever goes on with another voice begins with the sentence that was told last. That is the
    /// one in which the sound ended, or the next one if all of it was heard.
    fn tell_failed(&self, problem: Problem, told: Option<u16>, sent: Duration) {
        let ended_in = {
            let synthesized = lock(&self.synthesized);
            let mut begins = synthesized.begins.iter();
            begins.rfind(|(_, before)| *before <= sent).map(|it| it.0)
        };
        if let Some(index) = ended_in.filter(|it| told.is_some_and(|told| told < *it)) {
            self.tell_sentence(index);
        }
        self.tell_last(Event::VoiceFailed {
            speech: self.speech,
            problem,
        });
    }
}
