//! Keeps every order and what happened to it, so that nothing said to GRUVE is lost.
//!
//! Two places, with one rule about which words go where:
//!
//! - The **log** holds what happened, without anything that was heard.
//! - Each utterance has a **folder** with its recording, its words and its current state. The
//!   folder begins in memory-backed storage. Only [`Journal::keep`] moves it to disk, so
//!   overheard speech that was not meant for the assistant never gets there.
//!
//! Speech that belongs to no utterance is not written anywhere.

mod files;
mod folders;
mod log;
mod recording;
mod tidy;

use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};

use gruve_events::{Ending, Envelope, Event, SegId, UttId};

use folders::Folders;
use log::Log;

pub use folders::Order;
pub use recording::SAMPLE_RATE;
pub use tidy::Tidied;

/// Speech events that wait for their utterance. Older ones belonged to none.
const WAITING_LIMIT: usize = 256;

pub struct Journal {
    log: Log,
    folders: Folders,
    waiting: VecDeque<Envelope>,
}

impl Journal {
    /// `state` is on disk; `runtime` must be memory-backed, such as `$XDG_RUNTIME_DIR`.
    ///
    /// Speech that was still undecided when GRUVE stopped is deleted here, so only the running
    /// service may open the journal. [`Journal::order`] knows nothing of such an utterance.
    pub fn open(state: &Path, runtime: &Path) -> io::Result<Journal> {
        let mut folders = Folders::open(&state.join("orders"), &runtime.join("undecided"))?;
        // A segment can be recognised again after a restart, so its owner must be known.
        for (utt, envelope) in folders.read_heard()? {
            if let Home::Segment(seg) = belongs_to(&envelope.event) {
                folders.attach(seg, utt)?;
            }
        }
        Ok(Journal {
            log: Log::open(&state.join("log"))?,
            folders,
            waiting: VecDeque::new(),
        })
    }

    /// Everything that is still known, in order, for rebuilding the state after a restart.
    pub fn history(&self) -> io::Result<Vec<Envelope>> {
        let mut history = self.log.read()?;
        history.extend(
            self.folders
                .read_heard()?
                .into_iter()
                .map(|(_, heard)| heard),
        );
        history.sort_by_key(|envelope| envelope.seq);
        Ok(history)
    }

    /// Writes one event down. Call it before acting on the event.
    pub fn append(&mut self, envelope: &Envelope) -> io::Result<()> {
        match belongs_to(&envelope.event) {
            Home::Nowhere => Ok(()),
            // A full disk must not keep the folder in memory from following, so try both.
            Home::Log => {
                let logged = self.log.append(envelope);
                self.folders.follow(envelope)?;
                logged
            }
            Home::Utterance(utt) => {
                let followed = self.folders.follow(envelope);
                self.folders.write_heard(utt, envelope)?;
                followed
            }
            Home::Segment(seg) => {
                // New speech belongs to nobody yet, even if an old order had this number.
                if let Event::SpeechStart { .. } = envelope.event {
                    self.folders.detach(seg);
                }
                if let Some(utt) = self.folders.owner_of(seg) {
                    return self.folders.write_heard(utt, envelope);
                }
                if self.waiting.len() == WAITING_LIMIT {
                    self.waiting.pop_front();
                }
                self.waiting.push_back(envelope.clone());
                Ok(())
            }
        }
    }

    /// The segment turned out to belong to this utterance, whose beginning must be appended
    /// first. After an error it can be called again.
    pub fn attach(&mut self, seg: SegId, utt: UttId) -> io::Result<()> {
        self.folders.attach(seg, utt)?;
        let is_its_own = |envelope: &Envelope| belongs_to(&envelope.event) == Home::Segment(seg);
        while let Some(next) = self.waiting.iter().position(is_its_own) {
            self.folders.write_heard(utt, &self.waiting[next])?;
            self.waiting.remove(next);
        }
        Ok(())
    }

    /// Adds 16 kHz mono samples to the utterance's recording.
    pub fn record(&mut self, utt: UttId, samples: &[i16]) -> io::Result<()> {
        self.folders.record(utt, samples)
    }

    /// The utterance is meant for the assistant: from now on it is on disk. If the disk refuses
    /// it, it goes on in memory and [`Journal::tidy`] tries again.
    pub fn keep(&mut self, utt: UttId) -> io::Result<()> {
        self.folders.keep(utt)
    }

    /// Deletes everything about the utterance except what the log says.
    pub fn forget(&mut self, utt: UttId) -> io::Result<()> {
        self.folders.forget(utt)
    }

    /// The order's folder on disk, where pictures and workers' reports can go too. There is none
    /// while the order is only in memory, because a later move would leave them behind.
    pub fn folder(&self, utt: UttId) -> Option<&Path> {
        self.folders.path_on_disk(utt)
    }

    /// Every order and every utterance still under way.
    ///
    /// After a full disk this can hold orders whose events the log refused, so `history` does
    /// not have them. New utterances must be numbered after the highest number in either.
    pub fn orders(&self) -> impl Iterator<Item = &Order> {
        self.folders.orders()
    }

    pub fn order(&self, utt: UttId) -> Option<&Order> {
        self.folders.order(utt)
    }

    /// The recording so far as a WAV file, if anything was recorded.
    pub fn recording(&mut self, utt: UttId) -> io::Result<Option<PathBuf>> {
        self.folders.recording(utt)
    }

    /// Removes what is old. Orders that were not carried out always stay. An order that
    /// [`Journal::keep`] could not move, for example to a full disk, is tried again last. If it still cannot move,
    /// that is the error, although the clean-up is done.
    pub fn tidy(&mut self, now: jiff::Timestamp) -> io::Result<Tidied> {
        tidy::tidy(&mut self.folders, &self.log, now)
    }
}

/// Where an event is written.
#[derive(PartialEq)]
enum Home {
    Log,
    /// It carries words of this utterance.
    Utterance(UttId),
    /// It is about speech, whose utterance may not be known yet.
    Segment(SegId),
    Nowhere,
}

fn belongs_to(event: &Event) -> Home {
    match event {
        // Many per second, and only good for drawing.
        Event::SpeechLevel { .. } => Home::Nowhere,
        // Nothing may be written about speech that was not meant for us.
        Event::WakeRefused { .. } => Home::Nowhere,
        Event::SpeechStart { seg, .. }
        | Event::SpeechEnd { seg, .. }
        | Event::WakeHeard { seg, .. }
        | Event::TextSegment { seg, .. }
        | Event::TextFailed { seg, .. } => Home::Segment(*seg),
        Event::TextWhole { utt, .. } | Event::Shaped { utt, .. } | Event::UttText { utt, .. } => {
            Home::Utterance(*utt)
        }
        // The phrase was heard, and the utterance can still turn out not to be for us.
        Event::UttEnded {
            utt,
            ending: Ending::Phrase(_),
        } => Home::Utterance(*utt),
        // Every event is listed, so that a new one that carries words cannot slip in here.
        Event::MicUp { .. }
        | Event::MicDown { .. }
        | Event::PcAudio { .. }
        | Event::Dictation { .. }
        | Event::TextWholeFailed { .. }
        | Event::JudgeAnswer { .. }
        | Event::JudgeFailed { .. }
        | Event::ShapeFailed { .. }
        | Event::AgentUp
        | Event::AgentDown { .. }
        | Event::PromptAccepted { .. }
        | Event::PromptRefused { .. }
        | Event::PromptDone { .. }
        | Event::TurnStarted
        | Event::TurnEnded { .. }
        | Event::AgentRetry { .. }
        | Event::AgentAlive
        | Event::NewSessionDone { .. }
        | Event::ReportSeen { .. }
        | Event::ToolCall { .. }
        | Event::WorkerBegan { .. }
        | Event::WorkerProgress { .. }
        | Event::WorkerDone { .. }
        | Event::DeskAsk { .. }
        | Event::DeskAskGone { .. }
        | Event::DeskDone { .. }
        | Event::VoiceFirst { .. }
        | Event::VoiceSentence { .. }
        | Event::VoiceEnded { .. }
        | Event::VoiceFailed { .. }
        | Event::CuePlayed { .. }
        | Event::User { .. }
        | Event::KeptChosen { .. }
        | Event::Typed { .. }
        | Event::KeyTalk { .. }
        | Event::TimerFired { .. }
        | Event::Ear { .. }
        | Event::UttBegan { .. }
        | Event::UttEnded { .. }
        | Event::UttReopened { .. }
        | Event::UttStage { .. }
        | Event::UttRest { .. }
        | Event::Held { .. }
        | Event::RunOpen { .. }
        | Event::Notice { .. } => Home::Log,
    }
}
