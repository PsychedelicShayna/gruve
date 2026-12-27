//! A call is a separate sentence. The local recogniser and the keyword model must agree.

use std::ops::Range;
use std::path::Path;

use gruve_events::{Event, Phrase, SegId, Witness};
use gruve_machine::Limits;
use gruve_wake::{Model, SAMPLE_RATE, Spotter, is_call};

use crate::ListenerLauncher;
use crate::recordings::Recordings;

pub struct Listening {
    pub(crate) launcher: ListenerLauncher,
    pub limits: Limits,
    pub(crate) wake: Option<Wake>,
}

impl Listening {
    pub fn new(launcher: ListenerLauncher) -> Self {
        Self {
            launcher,
            limits: Limits::default(),
            wake: None,
        }
    }

    pub fn enable_wake(&mut self, phrase: Phrase, folder: &Path) -> anyhow::Result<()> {
        self.wake = Some(Wake {
            phrase,
            spotter: Spotter::load(folder, &Model::default())?,
            asleep: false,
            sentence: None,
        });
        Ok(())
    }
}

pub(crate) struct Wake {
    phrase: Phrase,
    spotter: Spotter,
    asleep: bool,
    sentence: Option<(SegId, Range<u64>)>,
}

impl Wake {
    pub fn forget(&mut self) {
        self.sentence = None;
    }

    pub fn arm(&mut self, asleep: bool) {
        self.asleep = asleep;
        self.sentence = None;
    }

    /// Idle speech gets no order, journal entry or subscriber. Only the most recent sentence can
    /// wake us; a new one, a key press or dictation invalidates any outstanding recognition.
    pub fn idle(&mut self, event: &Event, base: u64, recordings: &Recordings) -> bool {
        if !self.asleep || recordings.find_dictation().is_some() {
            return false;
        }
        match *event {
            Event::SpeechStart { seg, sample } => {
                self.sentence = Some((seg, base + sample..base + sample));
                true
            }
            Event::SpeechEnd { seg, to, .. } => {
                if let Some((number, range)) = &mut self.sentence
                    && *number == seg
                {
                    range.end = base + to;
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    pub fn confirm(&mut self, event: &Event, recordings: &Recordings) -> Option<(Phrase, u64)> {
        let Event::TextSegment {
            seg,
            text,
            last: true,
            witness,
            ..
        } = event
        else {
            return None;
        };
        let (_, range) = self.sentence.take_if(|(number, _)| number == seg)?;
        let rate = u64::from(SAMPLE_RATE);
        if *witness == Witness::Echo
            || range.is_empty()
            || recordings.find_dictation().is_some()
            || recordings.recent_end() > range.end + 3 * rate
            || !is_call(text, self.phrase)
        {
            return None;
        }
        // Give the acoustic model the weak onset before VAD and its trailing silence. Reset the
        // stream between sentences, even when the same recording offsets recur after a restart.
        let from = range.start.saturating_sub(3 * rate / 10);
        let to = recordings.recent_end().min(range.end + 3 * rate / 4);
        let samples = recordings.recent(from..to)?;
        self.spotter
            .hear(0, &samples)
            .iter()
            .any(|hit| hit.phrase == self.phrase)
            .then_some((self.phrase, range.start))
    }
}
