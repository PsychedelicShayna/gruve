//! Translates the state of the dictation service into cues.
//!
//! The service publishes its whole state as one JSON line whenever something changes. Only the
//! changes matter here. Whatever is already going on when the connection opens stays silent.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;

use anyhow::{Result, bail};
use gruve_events::Cue;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    /// Something is under way, so a cue may follow.
    GetReady,
    Play(Cue),
    /// Nothing is under way any more.
    Rest,
}

/// The part of the published state that decides about cues.
#[derive(Clone, Debug, Deserialize)]
struct Status {
    /// The recording: `idle`, `starting`, `recording` or `connected`, `transcribing`,
    /// `delivering`, `error`.
    state: String,
    /// The text: `idle`, `processing <step>`, `delivering`, `error`.
    pipeline: String,
    error: Option<String>,
    #[serde(default)]
    pending_submit: Option<String>,
}

impl Status {
    fn is_recording(&self) -> bool {
        // An engine that listens in phrases reports "connected".
        matches!(self.state.as_str(), "recording" | "connected")
    }

    fn is_cleaning_up(&self) -> bool {
        self.pipeline.starts_with("processing")
    }

    fn has_text_failure(&self) -> bool {
        // The next dictation clears the error but leaves the pipeline at "error".
        self.pipeline == "error" && self.error.is_some()
    }

    /// The person ended the dictation. The service puts that where it otherwise puts an error.
    fn was_cancelled(&self) -> bool {
        self.error.as_deref() == Some("cancelled")
    }

    fn has_text_under_way(&self) -> bool {
        self.is_cleaning_up() || self.pipeline == "delivering"
    }

    /// The service could not play a sound of its own. That says nothing about the dictation.
    fn has_sound_failure(&self) -> bool {
        self.error.as_ref().is_some_and(|why| {
            why.starts_with("start sound failed:") || why.starts_with("stop sound failed:")
        })
    }

    /// A start failed at once, while the service still showed the failure before it.
    fn is_refused_start_after(&self, last: &Status) -> bool {
        let both_failed = self.state == "error" && last.state == "error";
        let (Some(why), Some(last_why)) = (&self.error, &last.error) else {
            return false;
        };
        // An engine that failed often exits as well, or the wait for it ends without a word. If
        // the rest of a broken recording cannot be recognised either, that looks the same as a
        // refused start.
        let is_aftermath = why.is_empty() || why.starts_with("engine");
        let text_has_moved = self.pipeline != last.pipeline;
        both_failed && why != last_why && !is_aftermath && !text_has_moved
    }

    fn is_at_rest(&self) -> bool {
        // "delivering" stays for good if the engine exits while a text still waits.
        let has_stopped = matches!(self.state.as_str(), "idle" | "error" | "delivering");
        has_stopped && !self.has_text_under_way()
    }
}

/// Follows one connection to the service.
struct Dictation {
    last: Status,
    /// Recording is over and recognition has begun.
    is_recognising: bool,
    /// The message of the last failure that was heard. The service repeats it when it winds up.
    told_failure: Option<String>,
}

impl Dictation {
    fn join(mut status: Status) -> Dictation {
        if status.has_sound_failure() {
            status.error = None;
        }
        let is_recognising = status.state == "transcribing";
        // After a failed recording the service delivers what it has, and then repeats the error.
        let is_recovering = status.state == "delivering" && status.error.is_some();
        let has_failed = status.state == "error" || status.has_text_failure() || is_recovering;
        let told_failure = status.error.clone().filter(|_| has_failed);
        Dictation {
            last: status,
            is_recognising,
            told_failure,
        }
    }

    fn follow_text(&mut self, now: &Status) -> Vec<Cue> {
        if now.was_cancelled() {
            return Vec::new();
        }

        let is_first_failure = self.last.pipeline != "error";
        // With a change of the state, or after it has failed, it is the recording that failed.
        // Two failures with the same message look like one state that is sent twice.
        let is_another_failure =
            now.state == self.last.state && now.state != "error" && now.error != self.last.error;
        if now.has_text_failure() && (is_first_failure || is_another_failure) {
            self.told_failure = now.error.clone();
            let is_recognition = now
                .error
                .as_ref()
                .is_some_and(|why| why.starts_with("speech:"));
            let cue = if is_recognition {
                Cue::ErrorTranscribe
            } else if self.last.is_cleaning_up() {
                // Ordinary clean-up falls back to the raw text. Only a command, such as an edit
                // in Vim, is given up.
                Cue::ErrorAction
            } else {
                Cue::ErrorSend
            };
            return vec![cue];
        }

        if now.is_cleaning_up() && !self.last.is_cleaning_up() {
            return vec![Cue::Transcribed];
        }
        if now.pipeline == "idle" && self.last.has_text_under_way() {
            // Delivered. An error beside it says that clean-up failed and the raw text went out, or
            // only that no copy of the text could be kept.
            let is_raw = now
                .error
                .as_ref()
                .is_some_and(|why| !why.starts_with("transcript backup failed:"));
            return if is_raw {
                vec![Cue::Raw, Cue::Sent]
            } else {
                vec![Cue::Sent]
            };
        }
        Vec::new()
    }

    fn follow_recording(&mut self, now: &Status) -> Option<Cue> {
        if now.state == self.last.state {
            let is_refused_start = now.is_refused_start_after(&self.last);
            return is_refused_start.then_some(Cue::ErrorEngine);
        }

        match now.state.as_str() {
            // Both, because a start can fail before the service says that it is starting.
            "idle" | "starting" => {
                self.is_recognising = false;
                self.told_failure = None;
                now.was_cancelled().then_some(Cue::Closed)
            }
            "recording" | "connected" if !self.last.is_recording() => Some(Cue::Listening),
            "transcribing" => {
                self.is_recognising = true;
                Some(Cue::Transcribing)
            }
            "error" if now.error.is_none() || now.error != self.told_failure => {
                self.told_failure = now.error.clone();
                let cue = if self.is_recognising {
                    Cue::ErrorTranscribe
                } else {
                    Cue::ErrorEngine
                };
                Some(cue)
            }
            _ => None,
        }
    }

    fn follow(&mut self, mut now: Status) -> Vec<Signal> {
        if now.has_sound_failure() {
            now.error = self.last.error.clone();
        }
        let was_at_rest = self.last.is_at_rest();
        let has_begun = was_at_rest && !now.is_at_rest();
        let has_ended = !was_at_rest && now.is_at_rest();
        let text = self.follow_text(&now);
        let recording = self.follow_recording(&now);
        self.last = now;

        let cues = text.into_iter().chain(recording).map(Signal::Play);
        let begin = has_begun.then_some(Signal::GetReady);
        let end = has_ended.then_some(Signal::Rest);
        begin.into_iter().chain(cues).chain(end).collect()
    }

    /// The connection is gone. If a dictation was under way, it is lost, unless it was being
    /// cancelled.
    fn lose(&self) -> Vec<Signal> {
        let was_active = !self.last.is_at_rest();
        let cue = if self.last.was_cancelled() && self.last.state != "idle" {
            Some(Cue::Closed)
        } else {
            was_active.then_some(Cue::ErrorEngine)
        };
        let end = was_active.then_some(Signal::Rest);
        cue.map(Signal::Play).into_iter().chain(end).collect()
    }
}

/// Subscribes to the service and passes on signals until the connection ends.
///
/// It only listens: nothing it sends changes the service.
pub fn follow_service(socket: &Path, signal: impl FnMut(Signal)) -> Result<()> {
    subscribe(socket, signal, |_, _| {})
}

/// Follow reported activity rather than cue lifetimes. A lost subscription
/// ends a cue but cannot establish that dictation is over. After reconnecting,
/// the first valid idle status can safely release a previous pause.
pub fn follow_activity(socket: &Path, mut active: impl FnMut(bool)) -> Result<()> {
    subscribe(socket, |_| {}, |busy, _| active(busy))
}

/// A voice review can become available only after the recorder is idle.
pub fn follow_recording(socket: &Path, activity: impl FnMut(bool, Option<String>)) -> Result<()> {
    subscribe(socket, |_| {}, activity)
}

fn subscribe(
    socket: &Path,
    mut signal: impl FnMut(Signal),
    mut active: impl FnMut(bool, Option<String>),
) -> Result<()> {
    let mut connection = UnixStream::connect(socket)?;
    connection.write_all(b"{\"command\":\"subscribe\"}\n")?;

    let mut dictation: Option<Dictation> = None;
    for line in BufReader::new(connection).lines() {
        // The connection breaks off like this when the service is killed.
        let Ok(line) = line else { break };
        // The line itself stays out of the error, because it can contain dictated words.
        let Ok(status) = serde_json::from_str::<Status>(&line) else {
            active(true, None);
            if dictation.is_some_and(|dictation| !dictation.last.is_at_rest()) {
                signal(Signal::Rest);
            }
            bail!("the service sent something unexpected");
        };
        let busy = !status.is_at_rest();
        active(
            busy,
            if busy {
                None
            } else {
                status.pending_submit.clone()
            },
        );
        match &mut dictation {
            Some(dictation) => dictation.follow(status).into_iter().for_each(&mut signal),
            None => {
                if !status.is_at_rest() {
                    signal(Signal::GetReady);
                }
                dictation = Some(Dictation::join(status));
            }
        }
    }
    dictation
        .map_or_else(Vec::new, |dictation| dictation.lose())
        .into_iter()
        .for_each(signal);
    Ok(())
}
