//! What the microphone heard lately, in memory only. Others can read a stretch of it, and go on
//! reading while it grows.

use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex, MutexGuard},
    time::Duration,
};

use anyhow::{Result, bail};

const KEPT_SAMPLES: u64 = 15 * 16_000;
const LONGEST_WAIT: Duration = Duration::from_secs(1);

/// One recording, from opening the microphone to closing it.
pub struct Recording {
    state: Mutex<State>,
    changed: Condvar,
}

struct State {
    samples: VecDeque<i16>,
    /// The position of the oldest sample that is still here.
    oldest: u64,
    /// Speech that must stay whole. Only the last one can still be open, without an end.
    speech: VecDeque<(u64, Option<u64>)>,
    ended: bool,
}

impl State {
    fn newest(&self) -> u64 {
        self.oldest + self.samples.len() as u64
    }

    fn copy(&self, from: u64, to: u64) -> Vec<i16> {
        let (first, last) = (from - self.oldest, to - self.oldest);
        self.samples
            .range(first as usize..last as usize)
            .copied()
            .collect()
    }

    /// Speech can last longer than 15 s, so it goes as a whole, 15 s after its end.
    fn forget_old(&mut self) {
        let kept_from = self.newest().saturating_sub(KEPT_SAMPLES);
        while let Some((_, Some(end))) = self.speech.front()
            && *end < kept_from
        {
            self.speech.pop_front();
        }
        let kept_from = self
            .speech
            .front()
            .map_or(kept_from, |(start, _)| kept_from.min(*start));
        let forgotten = kept_from.saturating_sub(self.oldest);
        self.samples.drain(..forgotten as usize);
        self.oldest += forgotten;
    }
}

impl Recording {
    /// Positions go on from an earlier recording of the same source, so they never repeat.
    pub fn starting_at(sample: u64) -> Self {
        Self {
            state: Mutex::new(State {
                samples: VecDeque::new(),
                oldest: sample,
                speech: VecDeque::new(),
                ended: false,
            }),
            changed: Condvar::new(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Returns the position after the last sample.
    pub fn push(&self, pcm: &[i16]) -> u64 {
        let mut state = self.state();
        state.samples.extend(pcm);
        state.forget_old();
        self.changed.notify_all();
        state.newest()
    }

    pub fn speech_started(&self, from: u64) {
        self.state().speech.push_back((from, None));
    }

    /// Returns the samples of that speech and of the `heard_until` after it.
    pub fn speech_ended(&self, to: u64, heard_until: u64) -> Vec<i16> {
        let mut state = self.state();
        let Some((from, end)) = state.speech.back_mut() else {
            return Vec::new();
        };
        *end = Some(to);
        let from = (*from).max(state.oldest);
        state.copy(from, heard_until.min(state.newest()))
    }

    /// Everybody who still reads gets the rest, and then no more.
    pub fn end(&self) {
        self.state().ended = true;
        self.changed.notify_all();
    }

    /// Without `to`, it goes on until the recording ends.
    pub fn stretch(self: &Arc<Self>, from: u64, to: Option<u64>) -> Result<Stretch> {
        let oldest = self.state().oldest;
        if from < oldest {
            bail!("sample {from} is gone; the oldest is {oldest}");
        }
        Ok(Stretch {
            recording: Arc::clone(self),
            next: from,
            to: to.unwrap_or(u64::MAX),
        })
    }
}

/// Part of a recording, piece by piece as it becomes available.
pub struct Stretch {
    recording: Arc<Recording>,
    next: u64,
    to: u64,
}

impl Iterator for Stretch {
    type Item = Vec<i16>;

    /// An empty piece means that nothing came for a second. So whoever passes the samples on can see
    /// whether anybody still wants them.
    ///
    /// Ends early if the recording does, or if the reader falls so far behind that samples are gone.
    fn next(&mut self) -> Option<Vec<i16>> {
        if self.next >= self.to {
            return None;
        }
        let (state, _) = self
            .recording
            .changed
            .wait_timeout_while(self.recording.state(), LONGEST_WAIT, |state| {
                state.newest() <= self.next && !state.ended
            })
            .unwrap_or_else(|e| e.into_inner());
        let until = state.newest().min(self.to);
        if self.next < state.oldest {
            return None;
        }
        if until <= self.next {
            return (!state.ended).then(Vec::new);
        }
        let pcm = state.copy(self.next, until);
        self.next = until;
        Some(pcm)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: usize = 16_000;

    /// `seconds` of samples whose value is the second they belong to.
    fn push_seconds(recording: &Recording, seconds: std::ops::Range<usize>) {
        for second in seconds {
            recording.push(&vec![second as i16; SECOND]);
        }
    }

    #[test]
    fn keeps_fifteen_seconds() {
        let recording = Arc::new(Recording::starting_at(0));
        push_seconds(&recording, 0..20);
        assert!(recording.stretch(5 * 16_000 - 1, None).is_err());
        let to = Some(6 * 16_000);
        let heard: Vec<i16> = recording
            .stretch(5 * 16_000, to)
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(heard, vec![5; SECOND]);
    }

    #[test]
    fn speech_stays_whole_until_fifteen_seconds_after_its_end() {
        let recording = Arc::new(Recording::starting_at(0));
        push_seconds(&recording, 0..2);
        recording.speech_started(16_000);
        push_seconds(&recording, 2..22);
        let speech = recording.speech_ended(21 * 16_000, 22 * 16_000);
        assert_eq!(speech.len(), 21 * SECOND);
        push_seconds(&recording, 22..36);
        assert!(recording.stretch(16_000, None).is_ok());
        push_seconds(&recording, 36..38);
        assert!(recording.stretch(22 * 16_000, None).is_err());
        assert!(recording.stretch(23 * 16_000, None).is_ok());
    }

    #[test]
    fn a_stretch_follows_the_recording_to_its_end() {
        let recording = Arc::new(Recording::starting_at(100));
        recording.push(&[1, 2, 3]);
        let stretch = recording.stretch(101, None).unwrap();
        let reader = std::thread::spawn(move || stretch.flatten().collect::<Vec<_>>());
        recording.push(&[4, 5]);
        recording.end();
        assert_eq!(reader.join().unwrap(), [2, 3, 4, 5]);
    }

    #[test]
    fn a_reader_that_missed_samples_gets_no_more() {
        let recording = Arc::new(Recording::starting_at(0));
        recording.push(&[0; 10]);
        let mut stretch = recording.stretch(0, None).unwrap();
        assert_eq!(stretch.next().map(|pcm| pcm.len()), Some(10));
        push_seconds(&recording, 0..16);
        assert_eq!(stretch.next(), None);
    }
}
