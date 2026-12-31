//! Keeps every order and what happened to it, so that nothing said to GRUVE is lost.
//!
//! Three places, with one rule about which words go where:
//!
//! - The **log** holds what happened, without a single word that a person, a program or a model
//!   wrote. It can reach back for a long time.
//! - The **words** of the assistant, the workers and the desk are in a second log beside it,
//!   which holds the same events in full and only for a week.
//! - Each utterance has a **folder** with its recording, its words and its current state. The
//!   folder begins in memory-backed storage. Only [`Journal::keep`] moves it to disk, so
//!   overheard speech that was not meant for the assistant never gets there.
//!   What was typed is meant for the assistant from its first moment.
//!
//! Speech that belongs to no utterance is not written anywhere.

mod files;
mod folders;
mod log;
mod recording;
mod tidy;
mod words;

use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};

use gruve_events::{Ending, Envelope, Event, SegId, UttId};

use folders::Folders;
use log::Log;
use recording::read_samples;
use words::without_words;

pub use folders::Order;
pub use recording::SAMPLE_RATE;
pub use tidy::Tidied;

/// Speech events that wait for their utterance. Older ones belonged to none.
const WAITING_LIMIT: usize = 256;

pub struct Journal {
    log: Log,
    words: Log,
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
            words: Log::open(&state.join("words"))?,
            folders,
            waiting: VecDeque::new(),
        })
    }

    /// Everything that is still known, in order, for rebuilding the state after a restart. An
    /// event whose words are gone is still there, with empty texts.
    pub fn history(&self) -> io::Result<Vec<Envelope>> {
        let mut history = self.log.read()?;
        history.extend(self.words.read()?);
        history.extend(
            self.folders
                .read_heard()?
                .into_iter()
                .map(|(_, heard)| heard),
        );
        history.sort_by_key(|envelope| envelope.seq);
        // Of an event that is there twice, the log has the one without words, and it came first.
        history.dedup_by(|later, earlier| {
            let is_same = later.seq == earlier.seq;
            if is_same {
                std::mem::swap(later, earlier);
            }
            is_same
        });
        Ok(history)
    }

    /// Writes one event down. Call it before acting on the event.
    pub fn append(&mut self, envelope: &Envelope) -> io::Result<()> {
        match belongs_to(&envelope.event) {
            Home::Nowhere => Ok(()),
            // A full disk must not keep the folder in memory from following, so try both. The
            // folder first: a restart must not find an order in the log that has no words yet.
            Home::Log => {
                let followed = self.folders.follow(envelope);
                self.log.append(envelope)?;
                followed
            }
            Home::LogAndWords => {
                // The log first: a restart can do without the words, but not without the event.
                let logged = self.log.append(&without_words(envelope));
                self.words.append(envelope)?;
                logged
            }
            Home::Typed => {
                let logged = self.log.append(&without_words(envelope));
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

    /// The utterance that the segment was attached to.
    pub fn owner_of(&self, seg: SegId) -> Option<UttId> {
        self.folders.owner_of(seg)
    }

    /// Adds 16 kHz mono samples to the utterance's recording.
    pub fn record(&mut self, utt: UttId, samples: &[i16]) -> io::Result<()> {
        self.folders.record(utt, samples)
    }

    /// Adds samples from before those that the recording has, because it turned out to begin earlier.
    pub fn record_before(&mut self, utt: UttId, samples: &[i16]) -> io::Result<()> {
        self.folders.record_before(utt, samples)
    }

    /// The utterance is meant for the assistant: from now on it is on disk. If the disk refuses
    /// it, it goes on in memory and [`Journal::tidy`] tries again.
    pub fn keep(&mut self, utt: UttId) -> io::Result<()> {
        self.folders.keep(utt)
    }

    /// Deletes everything about the utterance except what the log says. What the assistant and
    /// the workers wrote about it goes with the week's words.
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

    /// The samples of the recording so far, if anything was recorded.
    pub fn samples(&mut self, utt: UttId) -> io::Result<Option<Vec<i16>>> {
        let path = self.recording(utt)?;
        path.map(|path| read_samples(&path)).transpose()
    }

    /// Removes what is old. Orders that were not carried out always stay. An order that
    /// [`Journal::keep`] could not move, for example to a full disk, is tried again last. If it still cannot move,
    /// that is the error, although the clean-up is done.
    pub fn tidy(&mut self, now: jiff::Timestamp) -> io::Result<Tidied> {
        tidy::tidy(&mut self.folders, &mut self.log, &mut self.words, now)
    }
}

/// Where an event is written.
#[derive(PartialEq)]
enum Home {
    /// It carries no text.
    Log,
    /// Somebody wrote the text in it, so the log gets it without, and the week's words in full.
    LogAndWords,
    /// The same, but its text belongs to the order that begins with it.
    Typed,
    /// It carries words of this utterance.
    Utterance(UttId),
    /// It is about speech, whose utterance may not be known yet.
    Segment(SegId),
    Nowhere,
}

fn belongs_to(event: &Event) -> Home {
    match event {
        // Many per second, and only good for drawing.
        Event::SpeechLevel { .. } | Event::LiveAudio { .. } | Event::LiveCaption { .. } => {
            Home::Nowhere
        }
        // Unaddressed speech and unsent drafts never belong to the journal.
        Event::WakeRefused { .. } | Event::OrderDraft { .. } => Home::Nowhere,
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
        Event::Typed { .. } | Event::Addressed { .. } => Home::Typed,
        // A microphone's name and the assistant's name for a call are text like any other.
        Event::MicUp { .. }
        | Event::TurnEnded { .. }
        | Event::ReportSeen { .. }
        | Event::ToolCall { .. }
        | Event::ShellStarted { .. }
        | Event::ShellEnded { .. }
        | Event::WorkerProgress { .. }
        | Event::WorkerDone { .. }
        | Event::DeskAsk { .. }
        | Event::DeskDone { .. }
        | Event::Held { .. }
        | Event::Notice { .. } => Home::LogAndWords,
        // Every event is listed, so that a new one that carries text cannot slip in here.
        Event::MicDown { .. }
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
        | Event::AgentBackground { .. }
        | Event::AgentRetry { .. }
        | Event::AgentAlive
        | Event::WindowStepOffered { .. }
        | Event::NewSessionWanted
        | Event::NewSessionDone { .. }
        | Event::CompactDone { .. }
        | Event::WorkerBegan { .. }
        | Event::DeskAskGone { .. }
        | Event::VoiceFirst { .. }
        | Event::VoiceSentence { .. }
        | Event::VoiceEnded { .. }
        | Event::VoiceFailed { .. }
        | Event::CuePlayed { .. }
        | Event::User { .. }
        | Event::KeptChosen { .. }
        | Event::KeyTalk { .. }
        | Event::TimerFired { .. }
        | Event::Ear { .. }
        | Event::UttBegan { .. }
        | Event::UttEnded { .. }
        | Event::UttReopened { .. }
        | Event::UttStage { .. }
        | Event::UttRest { .. }
        | Event::RunOpen { .. }
        | Event::VoiceAudible { .. }
        | Event::ResultsTold => Home::Log,
    }
}
