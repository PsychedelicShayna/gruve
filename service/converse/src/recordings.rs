//! What the microphone heard for each utterance, in memory, so that it can be recognised as a
//! whole and again. The journal has the same on disk.
//!
//! Positions count the microphone's samples.

use std::collections::VecDeque;
use std::ops::Range;

use gruve_events::{SegId, UttId};
use gruve_journal::SAMPLE_RATE;

/// Longer than one piece of speech, because an utterance can begin with one that already goes on.
const RECENT: usize = 30 * SAMPLE_RATE as usize;
/// The recogniser needs a little silence at the end.
const SILENCE_AFTER: u64 = 3 * SAMPLE_RATE as u64 / 4;

struct Recording {
    utt: UttId,
    first: u64,
    /// Where the microphone was when the key began it.
    pressed: u64,
    samples: Vec<i16>,
}

impl Recording {
    fn end(&self) -> u64 {
        self.first + self.samples.len() as u64
    }
}

/// One piece of speech.
struct Piece {
    seg: SegId,
    from: u64,
    /// With the silence after it. Nothing while it goes on.
    to: Option<u64>,
}

#[derive(Default)]
pub struct Recordings {
    /// What was heard last, whether or not it belongs to an utterance.
    recent: VecDeque<i16>,
    /// The position after it.
    end: u64,
    all: Vec<Recording>,
    /// The one that goes on.
    running: Option<UttId>,
    pieces: Vec<Piece>,
    /// Where only a sound of GRUVE was heard.
    own_sounds: Vec<Range<u64>>,
}

impl Recordings {
    fn find(&self, utt: UttId) -> Option<&Recording> {
        self.all.iter().find(|recording| recording.utt == utt)
    }

    /// Nothing of what was heard before this position is known, except whole utterances.
    pub fn go_on_at(&mut self, sample: u64) {
        self.end = sample;
    }

    /// Takes back an utterance from before a restart. No more than what was recent when the key
    /// was pressed is in it.
    pub fn restore(&mut self, utt: UttId, from: u64, pressed: u64, samples: Vec<i16>) {
        let oldest = pressed.saturating_sub(RECENT as u64);
        self.all.push(Recording {
            utt,
            first: from.clamp(oldest, pressed),
            pressed,
            samples,
        });
    }

    /// Returns what is new for the utterance that is being recorded. If samples are missing before
    /// these, silence takes their place, so that positions stay right.
    pub fn add(&mut self, from: u64, samples: &[i16]) -> Option<(UttId, Vec<i16>)> {
        let known = self.end.saturating_sub(from) as usize;
        let samples = samples.get(known..).unwrap_or_default();
        let gap = from.saturating_sub(self.end) as usize;

        self.end += (gap + samples.len()) as u64;
        // More silence than that would be forgotten at once.
        self.recent.extend(vec![0; gap.min(RECENT)]);
        self.recent.extend(samples);
        let too_many = self.recent.len().saturating_sub(RECENT);
        self.recent.drain(..too_many);

        let utt = self.running?;
        let recording = self.all.iter_mut().find(|it| it.utt == utt)?;
        let mut new = vec![0; gap];
        new.extend(samples);
        recording.samples.extend(&new);
        Some((utt, new))
    }

    /// Records the utterance from here on. Returns what was heard of it before. Whoever was speaking
    /// when the key was pressed had begun earlier.
    pub fn begin(&mut self, utt: UttId, from: u64, pressed: u64) -> Vec<i16> {
        let oldest = self.end - self.recent.len() as u64;
        let first = from.clamp(oldest, self.end);
        let samples: Vec<i16> = self
            .recent
            .range((first - oldest) as usize..)
            .copied()
            .collect();
        self.all.push(Recording {
            utt,
            first,
            pressed,
            samples: samples.clone(),
        });
        self.running = Some(utt);
        samples
    }

    pub fn stop(&mut self) {
        self.running = None;
    }

    pub fn forget(&mut self, utt: UttId) {
        self.all.retain(|recording| recording.utt != utt);
        if self.running == Some(utt) {
            self.running = None;
        }

        // What lies before all that is left is of no use any more.
        let oldest = self.end - self.recent.len() as u64;
        let oldest = self
            .all
            .iter()
            .fold(oldest, |oldest, it| oldest.min(it.first));
        self.pieces
            .retain(|piece| piece.to.is_none_or(|to| to > oldest));
        self.own_sounds.retain(|sound| sound.end > oldest);
    }

    pub fn note_start(&mut self, seg: SegId, from: u64) {
        self.pieces.push(Piece {
            seg,
            from,
            to: None,
        });
    }

    pub fn note_end(&mut self, seg: SegId, to: u64) {
        if let Some(piece) = self.pieces.iter_mut().find(|piece| piece.seg == seg) {
            piece.to = Some(to + SILENCE_AFTER);
        }
    }

    pub fn note_own_sound(&mut self, sound: Range<u64>) {
        self.own_sounds.push(sound);
    }

    /// Where this piece of speech is.
    pub fn find_piece(&self, seg: SegId) -> Option<Range<u64>> {
        let piece = self.pieces.iter().find(|piece| piece.seg == seg)?;
        Some(piece.from..piece.to?)
    }

    /// From the first piece of speech in the recording to the last. Everything, if nobody could
    /// say where they are. What was over before the key was pressed is no part of it, also if nobody
    /// knew that yet when the recording began.
    pub fn find_speech(&self, utt: UttId) -> Option<Range<u64>> {
        let recording = self.find(utt)?;
        let end = recording.end();
        // The newest samples can still be on their way.
        let last = match self.running {
            Some(running) if running == utt => u64::MAX,
            _ => end,
        };
        let pressed = recording.pressed + SILENCE_AFTER;
        let is_inside =
            |piece: &&Piece| piece.from < last && piece.to.is_none_or(|to| to > pressed);
        let pieces: Vec<&Piece> = self.pieces.iter().filter(is_inside).collect();
        let from = pieces.iter().map(|piece| piece.from).min();
        let to = pieces.iter().map(|piece| piece.to.unwrap_or(end)).max();
        Some(from.unwrap_or(recording.pressed)..to.unwrap_or(end))
    }

    /// Whether all of this has been recorded, or never will be.
    pub fn is_there(&self, utt: UttId, stretch: &Range<u64>) -> bool {
        self.running != Some(utt) || self.find(utt).is_some_and(|it| it.end() >= stretch.end)
    }

    /// The samples of this stretch, with silence in place of GRUVE's own sounds. Nothing if none
    /// are left.
    pub fn copy(&self, utt: UttId, stretch: &Range<u64>) -> Option<Vec<i16>> {
        let recording = self.find(utt)?;
        let from = stretch.start.max(recording.first);
        let to = stretch.end.min(recording.end());
        if from >= to {
            return None;
        }

        let place = |position: u64| (position.clamp(from, to) - from) as usize;
        let samples = &recording.samples[(from - recording.first) as usize..];
        let mut samples = samples[..place(to)].to_vec();
        for sound in &self.own_sounds {
            samples[place(sound.start)..place(sound.end)].fill(0);
        }
        Some(samples)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UTT: UttId = UttId(1);
    const SECOND: u64 = SAMPLE_RATE as u64;

    /// Samples that say where they are, in hundredths of a second.
    fn hear(recordings: &mut Recordings, from: u64, to: u64) -> Option<(UttId, Vec<i16>)> {
        let samples: Vec<i16> = (from..to).map(|at| (at / 160) as i16 + 1).collect();
        recordings.add(from, &samples)
    }

    #[test]
    fn an_utterance_can_begin_in_the_past() {
        let mut recordings = Recordings::default();
        assert_eq!(hear(&mut recordings, 0, 2 * SECOND), None);
        let before = recordings.begin(UTT, SECOND, 2 * SECOND);
        assert_eq!((before.len() as u64, before[0]), (SECOND, 101));

        let (utt, new) = hear(&mut recordings, 2 * SECOND, 3 * SECOND).unwrap();
        assert_eq!((utt, new[0]), (UTT, 201));
        recordings.stop();
        assert_eq!(hear(&mut recordings, 3 * SECOND, 4 * SECOND), None);

        let all = recordings.copy(UTT, &(0..9 * SECOND)).unwrap();
        assert_eq!(all.len() as u64, 2 * SECOND);
        assert_eq!((all[0], all[all.len() - 1]), (101, 300));
    }

    #[test]
    fn positions_stay_right_when_samples_are_missing_or_come_twice() {
        let mut recordings = Recordings::default();
        recordings.begin(UTT, 0, 0);
        hear(&mut recordings, 0, SECOND);
        hear(&mut recordings, SECOND / 2, 2 * SECOND);
        let (_, new) = hear(&mut recordings, 3 * SECOND, 4 * SECOND).unwrap();
        assert_eq!(new.len() as u64, 2 * SECOND);

        let all = recordings.copy(UTT, &(0..4 * SECOND)).unwrap();
        let at = |second: u64| all[(second * SECOND) as usize];
        assert_eq!([at(0), at(1), at(2), at(3)], [1, 101, 0, 301]);
        assert_eq!(all.len() as u64, 4 * SECOND);
    }

    #[test]
    fn a_long_silence_does_not_fill_the_memory() {
        let mut recordings = Recordings::default();
        hear(&mut recordings, 0, SECOND);
        hear(&mut recordings, 1_000_000 * SECOND, 1_000_001 * SECOND);
        assert_eq!(recordings.recent.len(), RECENT);
        let before = recordings.begin(UTT, 1_000_000 * SECOND, 1_000_001 * SECOND);
        assert_eq!(before.len() as u64, SECOND);
    }

    #[test]
    fn the_whole_goes_from_the_first_piece_of_speech_to_the_last() {
        let mut recordings = Recordings::default();
        recordings.begin(UTT, 0, 0);
        hear(&mut recordings, 0, 10 * SECOND);
        assert_eq!(recordings.find_speech(UTT), Some(0..10 * SECOND));

        recordings.note_start(SegId(1), 2 * SECOND);
        assert_eq!(recordings.find_speech(UTT), Some(2 * SECOND..10 * SECOND));
        recordings.note_end(SegId(1), 3 * SECOND);
        recordings.note_start(SegId(2), 5 * SECOND);
        recordings.note_end(SegId(2), 10 * SECOND);
        let speech = recordings.find_speech(UTT).unwrap();
        assert_eq!(speech, 2 * SECOND..10 * SECOND + SILENCE_AFTER);

        // The last samples are on their way, until nothing more can come.
        assert!(!recordings.is_there(UTT, &speech));
        recordings.stop();
        assert!(recordings.is_there(UTT, &speech));
        let samples = recordings.copy(UTT, &speech).unwrap();
        assert_eq!(samples.len() as u64, 8 * SECOND);

        // What is said later belongs to somebody else.
        recordings.note_start(SegId(3), 12 * SECOND);
        assert_eq!(recordings.find_speech(UTT).unwrap().start, 2 * SECOND);
        assert!(recordings.find_speech(UTT).unwrap().end <= 11 * SECOND);
    }

    #[test]
    fn words_from_before_the_key_are_left_out() {
        let mut recordings = Recordings::default();
        hear(&mut recordings, 0, 5 * SECOND);
        recordings.note_start(SegId(1), SECOND);
        // They seem to go on, so the recording begins with them.
        recordings.begin(UTT, SECOND, 5 * SECOND);
        hear(&mut recordings, 5 * SECOND, 10 * SECOND);
        assert_eq!(recordings.find_speech(UTT).unwrap().start, SECOND);

        recordings.note_end(SegId(1), 5 * SECOND);
        let nothing = 5 * SECOND..10 * SECOND;
        assert_eq!(recordings.find_speech(UTT), Some(nothing));
        recordings.note_start(SegId(2), 6 * SECOND);
        recordings.note_end(SegId(2), 7 * SECOND);
        let second = 6 * SECOND..7 * SECOND + SILENCE_AFTER;
        assert_eq!(recordings.find_speech(UTT), Some(second));

        // A moment longer, and the sentence went on.
        recordings.note_end(SegId(1), 5 * SECOND + 1);
        assert_eq!(recordings.find_speech(UTT).unwrap().start, SECOND);
    }

    #[test]
    fn own_sounds_are_silent_for_the_recogniser() {
        let mut recordings = Recordings::default();
        recordings.begin(UTT, 0, 0);
        hear(&mut recordings, 0, 3 * SECOND);
        recordings.note_own_sound(SECOND..2 * SECOND);
        let samples = recordings.copy(UTT, &(SECOND / 2..3 * SECOND)).unwrap();
        let at = |half: usize| samples[half * SECOND as usize / 2];
        assert_eq!([at(0), at(1), at(2), at(3)], [51, 0, 0, 201]);
    }

    #[test]
    fn nothing_is_left_of_a_forgotten_utterance() {
        let mut recordings = Recordings::default();
        recordings.begin(UTT, 0, 0);
        hear(&mut recordings, 0, SECOND);
        recordings.note_start(SegId(1), 0);
        recordings.note_end(SegId(1), SECOND / 2);
        recordings.note_own_sound(0..10);
        hear(&mut recordings, 100 * SECOND, 101 * SECOND);
        recordings.forget(UTT);
        assert_eq!(recordings.copy(UTT, &(0..SECOND)), None);
        assert_eq!(recordings.find_piece(SegId(1)), None);
        assert!(recordings.own_sounds.is_empty());
        assert_eq!(hear(&mut recordings, 101 * SECOND, 102 * SECOND), None);
    }

    #[test]
    fn an_utterance_from_before_a_restart_has_its_old_place() {
        let recent = RECENT as u64;
        for from in [100, recent + 500] {
            let mut recordings = Recordings::default();
            recordings.add(0, &vec![1; RECENT + 1_000]);
            let pressed = recent + 1_000;
            let samples = recordings.begin(UttId(1), from, pressed);
            let everything = 0..2 * recent;

            let mut restored = Recordings::default();
            restored.restore(UttId(1), from, pressed, samples);
            assert_eq!(restored.copy(UttId(1), &everything).map(|it| it.len()), {
                recordings.copy(UttId(1), &everything).map(|it| it.len())
            });
            // The words that it began with seem to go on, and then they were over before the key.
            let find_start = |it: &Recordings| it.find_speech(UttId(1)).unwrap().start;
            for (to, start) in [(pressed + 1, from), (pressed, pressed)] {
                for it in [&mut recordings, &mut restored] {
                    it.note_start(SegId(1), from);
                    it.note_end(SegId(1), to);
                    assert_eq!(find_start(it), start);
                    it.pieces.clear();
                }
            }
        }
    }
}
