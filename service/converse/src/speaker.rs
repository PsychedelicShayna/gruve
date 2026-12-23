//! Plays the sounds of a conversation, and tells when each has been heard, or that it never was.

use std::collections::VecDeque;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use gruve_events::{Cue, State};
use gruve_sound::{Heard, Output, Pack, Played, Sound, Tape};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::task::AbortHandle;
use tokio::time::{Instant, sleep, sleep_until};

/// An open stream keeps the audio device awake.
const CLOSE_AFTER: Duration = Duration::from_secs(60);
/// How soon a lost speaker is noticed while a sound still has to be heard.
const CHECK_EVERY: Duration = Duration::from_secs(1);
/// How much a tape records at a time.
const TAPE_STEP: Duration = Duration::from_millis(20);

/// A sound that was heard to its end, and the event that asked for it.
pub struct HeardCue {
    pub cue: Cue,
    pub asked_by: u64,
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
    lost: VecDeque<(Cue, u64)>,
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
        Heard::Cue { cue, asked_by } => Some(HeardCue { cue, asked_by }),
        Heard::Speech(_) => None,
    }
}

/// Lets time pass on the tape as it passes everywhere else.
async fn run_tape(tape: Tape, played: Receiver<Played>, reports: UnboundedSender<HeardCue>) {
    while !reports.is_closed() {
        sleep(TAPE_STEP).await;
        tape.advance(TAPE_STEP);
        for report in played.try_iter().filter_map(find_cue) {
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
            lost: VecDeque::new(),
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

    /// What was not heard by now never will be.
    fn close(&mut self) {
        self.open = None;
        self.lost.extend(self.awaited.drain(..));
    }

    fn close_if_lost(&mut self) {
        if self.open.as_ref().is_some_and(|open| !open.sound.is_open()) {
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
            self.awaited.push((cue, asked_by));
        }
        Ok(())
    }

    /// Silences everything that plays or waits, and plays the sound for "stopped".
    pub fn stop(&mut self, asked_by: u64) -> anyhow::Result<()> {
        let stopped = self.find_open().map(|sound| sound.stop(asked_by));
        self.awaited.clear();
        self.lost.clear();
        stopped?;
        self.awaited.push((Cue::Say(State::Cancelled), asked_by));
        Ok(())
    }

    fn note_heard(&mut self, played: &HeardCue) {
        let is_it = |awaited: &(Cue, u64)| *awaited == (played.cue, played.asked_by);
        if let Some(place) = self.awaited.iter().position(is_it) {
            self.awaited.remove(place);
        }
    }

    /// What became of the next sound. May be dropped halfway.
    pub async fn next(&mut self) -> Outcome {
        loop {
            tokio::select! {
                biased;
                Some(played) = self.heard.recv() => {
                    self.note_heard(&played);
                    return Outcome::Heard(played);
                }
                () = std::future::ready(()), if !self.lost.is_empty() => {
                    if let Some((cue, asked_by)) = self.lost.pop_front() {
                        return Outcome::Lost { cue, asked_by };
                    }
                }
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

    #[tokio::test(start_paused = true)]
    async fn a_sound_that_never_ends_is_reported_as_lost() {
        let (mut speaker, _) = begin();
        let question = Cue::Say(State::NeedsInput);
        speaker.play(Cue::Working, 0, 1).unwrap();
        speaker.play(question, 0, 2).unwrap();
        // The device takes no more samples.
        speaker
            .open
            .as_ref()
            .unwrap()
            .tape_runner
            .as_ref()
            .unwrap()
            .abort();

        let Outcome::Lost { cue, asked_by } = speaker.next().await else {
            panic!("nobody can have heard it");
        };
        assert_eq!((cue, asked_by), (question, 2));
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
        assert!(timeout(CLOSE_AFTER * 2, speaker.next()).await.is_err());
    }
}
