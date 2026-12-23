//! Plays the sounds of a conversation, and tells when each has been heard.

use std::sync::mpsc::Receiver;
use std::time::Duration;

use gruve_events::Cue;
use gruve_sound::{Heard, Output, Pack, Played, Sound, Tape};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::time::{Instant, sleep, sleep_until};

/// An open stream keeps the audio device awake.
const CLOSE_AFTER: Duration = Duration::from_secs(60);
/// How much a tape records at a time.
const TAPE_STEP: Duration = Duration::from_millis(20);

/// A sound that was heard to its end, and the event that asked for it.
pub struct HeardCue {
    pub cue: Cue,
    pub asked_by: u64,
}

pub struct Speaker {
    pack: Pack,
    /// Records in memory instead of playing aloud.
    tape: Option<Tape>,
    sound: Option<Sound>,
    last_cue: Instant,
    reports: UnboundedSender<HeardCue>,
    heard: UnboundedReceiver<HeardCue>,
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
            sound: None,
            last_cue: Instant::now(),
            reports,
            heard,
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

    fn open(&self) -> anyhow::Result<Sound> {
        let reports = self.reports.clone();
        match &self.tape {
            Some(tape) => {
                let sound = Sound::open(&self.pack, Output::Memory(tape.clone()))?;
                tokio::spawn(run_tape(tape.clone(), sound.events(), reports));
                Ok(sound)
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
                Ok(sound)
            }
        }
    }

    fn find_open(&mut self) -> anyhow::Result<&Sound> {
        self.last_cue = Instant::now();
        let sound = match self.sound.take().filter(Sound::is_open) {
            Some(sound) => sound,
            None => self.open()?,
        };
        Ok(self.sound.insert(sound))
    }

    /// `asked_by` is the event for which the machine wants it. An error means that nobody will
    /// hear it.
    pub fn play(&mut self, cue: Cue, trim_db: i8, asked_by: u64) -> anyhow::Result<()> {
        self.find_open()?.cue(cue, trim_db, asked_by);
        Ok(())
    }

    /// Silences everything that plays or waits, and plays the sound for "stopped".
    pub fn stop(&mut self, asked_by: u64) -> anyhow::Result<()> {
        self.find_open()?.stop(asked_by);
        Ok(())
    }

    /// The next sound that was heard to its end. May be dropped halfway.
    pub async fn next(&mut self) -> HeardCue {
        loop {
            tokio::select! {
                Some(played) = self.heard.recv() => return played,
                () = sleep_until(self.last_cue + CLOSE_AFTER), if self.sound.is_some() => {
                    self.sound = None;
                }
            }
        }
    }
}
