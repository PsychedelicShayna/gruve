//! Plays cues beside the dictation service. The service does not know about it.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::Duration;

use anyhow::Result;
use gruve_sound::dictation::{Signal, follow_service};
use gruve_sound::{Output, Pack, Sound};

const RECONNECT_AFTER: Duration = Duration::from_secs(1);
/// An open stream keeps the audio device awake, so it closes this long after a dictation.
const CLOSE_SPEAKER_AFTER: Duration = Duration::from_secs(60);

/// Stays with the service across its restarts.
fn watch_service(socket: PathBuf, signals: &Sender<Signal>) {
    let mut last_problem = None;
    loop {
        let result = follow_service(&socket, |signal| {
            let _ = signals.send(signal);
        });
        let problem = result
            .err()
            .map(|why| format!("{}: {why:#}", socket.display()));
        if let Some(problem) = &problem
            && last_problem.as_ref() != Some(problem)
        {
            eprintln!("gruve-sound: waiting for the dictation service: {problem}");
        }
        last_problem = problem;
        thread::sleep(RECONNECT_AFTER);
    }
}

fn open_speaker(pack: &Pack) -> Option<Sound> {
    Sound::open(pack, Output::Speaker)
        .inspect_err(|why| eprintln!("gruve-sound: cannot open the speaker: {why:#}"))
        .ok()
}

fn play_signals(signals: &Receiver<Signal>, pack: &Pack) -> Result<()> {
    let mut speaker: Option<Sound> = None;
    let mut is_dictating = false;
    loop {
        let signal = match &speaker {
            // Someone may speak for minutes, and then the next cue must come at once.
            Some(_) if is_dictating => signals.recv()?,
            None => signals.recv()?,
            Some(_) => match signals.recv_timeout(CLOSE_SPEAKER_AFTER) {
                Ok(signal) => signal,
                Err(RecvTimeoutError::Timeout) => {
                    speaker = None;
                    continue;
                }
                Err(gone) => return Err(gone.into()),
            },
        };

        match signal {
            Signal::GetReady => is_dictating = true,
            Signal::Rest => {
                is_dictating = false;
                continue;
            }
            Signal::Play(_) => {}
        }

        // Opened before the first cue is due, so that "go ahead" comes without delay.
        speaker = speaker
            .filter(Sound::is_open)
            .or_else(|| open_speaker(pack));
        if let (Some(speaker), Signal::Play(cue)) = (&speaker, signal) {
            speaker.cue(cue, 0, 0);
        }
    }
}

pub fn follow(socket: PathBuf, pack: &Pack) -> Result<()> {
    let (sender, signals) = channel();
    thread::Builder::new()
        .name("dictation".into())
        .spawn(move || watch_service(socket, &sender))?;
    play_signals(&signals, pack)
}
