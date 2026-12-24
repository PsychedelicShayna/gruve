//! Plays the sounds of a conversation, and tells when each has been heard, or that it never was.

use std::collections::VecDeque;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use gruve_events::{Cue, State};
use gruve_sound::{Heard, Output, Pack, Played, SAMPLE_RATE, Sound, Tape};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::task::AbortHandle;
use tokio::time::{Instant, sleep, sleep_until};

use crate::clock::Clock;

/// An open stream keeps the audio device awake.
const CLOSE_AFTER: Duration = Duration::from_secs(60);
/// How soon a lost speaker is noticed while a sound still has to be heard.
const CHECK_EVERY: Duration = Duration::from_secs(1);
/// The longest time without the end of any sound while one has to be heard. A device needs a
/// moment to wake up, and no sound lasts longer than two seconds.
const STALL_LIMIT: Duration = Duration::from_secs(10);
/// How much a tape records at a time.
const TAPE_STEP: Duration = Duration::from_millis(20);

/// A sound that was heard to its end, and the event that asked for it.
pub struct HeardCue {
    pub cue: Cue,
    pub asked_by: u64,
    /// Its first and last sample, in milliseconds of the system's monotonic clock.
    pub start_ms: u64,
    pub end_ms: u64,
}

/// What became of a sound.
pub enum Outcome {
    Heard(HeardCue),
    /// The speaker went away before its end.
    Lost {
        cue: Cue,
        asked_by: u64,
    },
}

struct Open {
    sound: Sound,
    /// Moves the tape on, if there is one.
    tape_runner: Option<AbortHandle>,
}

impl Drop for Open {
    fn drop(&mut self) {
        if let Some(runner) = &self.tape_runner {
            runner.abort();
        }
    }
}

pub struct Speaker {
    pack: Pack,
    /// Records in memory instead of playing aloud.
    tape: Option<Tape>,
    open: Option<Open>,
    last_cue: Instant,
    checked: Instant,
    reports: UnboundedSender<HeardCue>,
    heard: UnboundedReceiver<HeardCue>,
    /// Sounds that have to be heard, each with the event that asked for it.
    awaited: Vec<(Cue, u64)>,
    /// When the first of these was asked for, or the last sound ended.
    moved_on: Instant,
    /// Known, and not told yet.
    outcomes: VecDeque<Outcome>,
}

/// These are true for a moment only, and the sound crate leaves them out when they are late.
fn may_go_unheard(cue: Cue) -> bool {
    matches!(
        cue,
        Cue::Transcribing | Cue::Transcribed | Cue::Working | Cue::Say(State::Progress)
    )
}

/// Speech is reported as well, but there is none yet.
fn find_cue(played: Played) -> Option<HeardCue> {
    match played.what {
        Heard::Cue { cue, asked_by } => Some(HeardCue {
            cue,
            asked_by,
            start_ms: played.start.as_millis() as u64,
            end_ms: played.end.as_millis() as u64,
        }),
        Heard::Speech(_) => None,
    }
}

/// Lets time pass on the tape as it passes everywhere else.
async fn run_tape(tape: Tape, played: Receiver<Played>, reports: UnboundedSender<HeardCue>) {
    let clock = Clock::start();
    let seconds = tape.samples().len() as f64 / f64::from(SAMPLE_RATE);
    let mut length = Duration::from_secs_f64(seconds);
    while !reports.is_closed() {
        sleep(TAPE_STEP).await;
        tape.advance(TAPE_STEP);
        length += TAPE_STEP;
        // The tape counts from its beginning.
        let began_ms = clock.now_ms().saturating_sub(length.as_millis() as u64);
        for mut report in played.try_iter().filter_map(find_cue) {
            report.start_ms += began_ms;
            report.end_ms += began_ms;
            let _ = reports.send(report);
        }
    }
}

impl Speaker {
    fn new(pack: Pack, tape: Option<Tape>) -> Speaker {
        let (reports, heard) = mpsc::unbounded_channel();
        Speaker {
            pack,
            tape,
            open: None,
            last_cue: Instant::now(),
            checked: Instant::now(),
            reports,
            heard,
            awaited: Vec::new(),
            moved_on: Instant::now(),
            outcomes: VecDeque::new(),
        }
    }

    /// The speaker of this computer. It is opened for the first sound.
    pub fn aloud(pack: Pack) -> Speaker {
        Speaker::new(pack, None)
    }

    /// Nothing is played aloud.
    pub fn on_tape(pack: Pack, tape: Tape) -> Speaker {
        Speaker::new(pack, Some(tape))
    }

    fn open(&self) -> anyhow::Result<Open> {
        let reports = self.reports.clone();
        match &self.tape {
            Some(tape) => {
                let sound = Sound::open(&self.pack, Output::Memory(tape.clone()))?;
                let runner = tokio::spawn(run_tape(tape.clone(), sound.events(), reports));
                Ok(Open {
                    sound,
                    tape_runner: Some(runner.abort_handle()),
                })
            }
            None => {
                let sound = Sound::open(&self.pack, Output::Speaker)?;
                let played = sound.events();
                std::thread::Builder::new()
                    .name("sounds-heard".into())
                    .spawn(move || {
                        let mut heard = played.iter().filter_map(find_cue);
                        heard.try_for_each(|report| reports.send(report))
                    })?;
                Ok(Open {
                    sound,
                    tape_runner: None,
                })
            }
        }
    }

    fn note_heard(&mut self, played: HeardCue) {
        self.moved_on = Instant::now();
        let is_it = |awaited: &(Cue, u64)| *awaited == (played.cue, played.asked_by);
        let place = self.awaited.iter().position(is_it);
        if let Some(place) = place {
            self.awaited.remove(place);
        }
        // Otherwise it was given up already, and a second outcome would contradict that.
        if place.is_some() || may_go_unheard(played.cue) {
            self.outcomes.push_back(Outcome::Heard(played));
        }
    }

    fn note_all_heard(&mut self) {
        while let Ok(played) = self.heard.try_recv() {
            self.note_heard(played);
        }
    }

    fn wait_for(&mut self, cue: Cue, asked_by: u64) {
        if self.awaited.is_empty() {
            self.moved_on = Instant::now();
        }
        self.awaited.push((cue, asked_by));
    }

    /// What was not heard by now never will be.
    fn close(&mut self) {
        self.open = None;
        self.note_all_heard();
        let lost = self.awaited.drain(..);
        self.outcomes
            .extend(lost.map(|(cue, asked_by)| Outcome::Lost { cue, asked_by }));
    }

    fn close_if_lost(&mut self) {
        // The conversation may have been too busy to look, while the sounds went on.
        self.note_all_heard();
        let is_gone = self.open.as_ref().is_some_and(|open| !open.sound.is_open());
        let is_stalled = !self.awaited.is_empty() && self.moved_on.elapsed() >= STALL_LIMIT;
        if is_gone || is_stalled {
            self.close();
        }
    }

    fn find_open(&mut self) -> anyhow::Result<&Sound> {
        self.last_cue = Instant::now();
        self.close_if_lost();
        let open = match self.open.take() {
            Some(open) => open,
            None => self.open()?,
        };
        Ok(&self.open.insert(open).sound)
    }

    /// `asked_by` is the event for which the machine wants it. An error means that nobody will
    /// hear it.
    pub fn play(&mut self, cue: Cue, trim_db: i8, asked_by: u64) -> anyhow::Result<()> {
        self.find_open()?.cue(cue, trim_db, asked_by);
        if !may_go_unheard(cue) {
            self.wait_for(cue, asked_by);
        }
        Ok(())
    }

    /// Silences everything that plays or waits, and plays the sound for "stopped". What was cut
    /// off is not missed.
    pub fn stop(&mut self, asked_by: u64) -> anyhow::Result<()> {
        self.note_all_heard();
        self.awaited.clear();
        self.outcomes
            .retain(|outcome| matches!(outcome, Outcome::Heard(_)));
        self.find_open()?.stop(asked_by);
        self.wait_for(Cue::Say(State::Cancelled), asked_by);
        Ok(())
    }

    /// Whether it still has to tell what became of a sound.
    pub fn is_anything_awaited(&self) -> bool {
        !self.awaited.is_empty() || !self.outcomes.is_empty()
    }

    /// What became of the next sound. May be dropped halfway.
    pub async fn next(&mut self) -> Outcome {
        loop {
            self.note_all_heard();
            if let Some(outcome) = self.outcomes.pop_front() {
                return outcome;
            }
            tokio::select! {
                Some(played) = self.heard.recv() => self.note_heard(played),
                () = sleep_until(self.last_cue + CLOSE_AFTER), if self.open.is_some() => {
                    self.close();
                }
                () = sleep_until(self.checked + CHECK_EVERY), if !self.awaited.is_empty() => {
                    self.checked = Instant::now();
                    self.close_if_lost();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use tokio::time::timeout;

    use super::*;

    fn begin() -> (Speaker, Tape) {
        let tape = Tape::default();
        (Speaker::on_tape(Pack::built_in(), tape.clone()), tape)
    }

    #[tokio::test(start_paused = true)]
    async fn a_tape_that_was_opened_again_runs_as_fast_as_before() {
        let (mut speaker, tape) = begin();
        for asked_by in 1..=3 {
            speaker.play(Cue::Sent, 0, asked_by).unwrap();
            let idle = async {
                loop {
                    speaker.next().await;
                }
            };
            let _: Result<(), _> = timeout(CLOSE_AFTER * 2, idle).await;
            assert!(speaker.open.is_none());
        }

        speaker.play(Cue::Sent, 0, 4).unwrap();
        let before = tape.samples().len();
        sleep(Duration::from_secs(2)).await;
        let seconds = (tape.samples().len() - before) as f64 / f64::from(gruve_sound::SAMPLE_RATE);
        assert!((1.9..2.1).contains(&seconds), "{seconds} s");
    }

    /// From now on, the device takes no more samples.
    fn stall(speaker: &Speaker) {
        let open = speaker.open.as_ref().unwrap();
        open.tape_runner.as_ref().unwrap().abort();
    }

    #[tokio::test(start_paused = true)]
    async fn a_sound_that_never_ends_is_lost_whatever_else_is_asked_for() {
        let (mut speaker, _) = begin();
        let question = Cue::Say(State::NeedsInput);
        speaker.play(question, 0, 2).unwrap();
        stall(&speaker);
        for asked_by in 3..=5 {
            assert!(timeout(STALL_LIMIT / 4, speaker.next()).await.is_err());
            speaker.play(Cue::Working, 0, asked_by).unwrap();
        }

        assert!(speaker.is_anything_awaited());
        let outcome = timeout(STALL_LIMIT / 2, speaker.next()).await;
        let Ok(Outcome::Lost { cue, asked_by }) = outcome else {
            panic!("nobody can have heard it");
        };
        assert!(!speaker.is_anything_awaited());
        assert_eq!((cue, asked_by), (question, 2));
        assert!(timeout(CLOSE_AFTER, speaker.next()).await.is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn sounds_that_go_on_unwatched_are_no_stall() {
        const SOUNDS: u64 = 30;
        let (mut speaker, _) = begin();
        for asked_by in 1..=SOUNDS {
            speaker
                .play(Cue::Say(State::Complete), 0, asked_by)
                .unwrap();
        }
        sleep(STALL_LIMIT + CHECK_EVERY).await;
        assert!((1..SOUNDS as usize).contains(&speaker.heard.len()));

        speaker.play(Cue::Say(State::Yes), 0, SOUNDS + 1).unwrap();
        for expected in 1..=SOUNDS + 1 {
            let outcome = speaker.next().await;
            assert!(
                matches!(outcome, Outcome::Heard(HeardCue { asked_by, .. }) if asked_by == expected)
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_sound_has_one_outcome_even_if_the_speaker_is_lost_right_after_it() {
        let (mut speaker, _) = begin();
        speaker.play(Cue::Sent, 0, 1).unwrap();
        speaker.play(Cue::Say(State::Yes), 0, 2).unwrap();
        // The first one ends, and nobody looks.
        while speaker.heard.is_empty() {
            sleep(TAPE_STEP).await;
        }
        speaker.close();

        assert!(matches!(
            speaker.next().await,
            Outcome::Heard(HeardCue { asked_by: 1, .. })
        ));
        assert!(matches!(
            speaker.next().await,
            Outcome::Lost { asked_by: 2, .. }
        ));
        assert!(timeout(CLOSE_AFTER, speaker.next()).await.is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn what_was_stopped_is_not_missed() {
        let (mut speaker, _) = begin();
        speaker.play(Cue::Say(State::NeedsInput), 0, 1).unwrap();
        speaker.stop(2).unwrap();

        let Outcome::Heard(played) = speaker.next().await else {
            panic!("it plays");
        };
        assert_eq!(played.cue, Cue::Say(State::Cancelled));
        assert!(!speaker.is_anything_awaited());
        assert!(timeout(CLOSE_AFTER * 2, speaker.next()).await.is_err());
    }
}
