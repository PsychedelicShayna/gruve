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
/// The newest sample known at a key press can be so much older than the key press itself.
const KEY_LAG: u64 = SAMPLE_RATE as u64 / 10;

struct Recording {
    utt: UttId,
    first: u64,
    /// Where the microphone was when the key began it.
    pressed: u64,
    /// Where it was when the key began the next one. What begins from there on is no part of this.
    next_pressed: Option<u64>,
    /// Where it was when the utterance ended.
    ended: Option<u64>,
    /// All speech that began before that is known.
    is_all_told: bool,
    /// More sound can come.
    is_open: bool,
    samples: Vec<i16>,
}

impl Recording {
    fn end(&self) -> u64 {
        self.first + self.samples.len() as u64
    }

    /// Where the last word can have begun that is a part of it. If GRUVE died before its end, that is
    /// the last sample, whatever was recorded since.
    fn find_last_beginning(&self) -> Option<u64> {
        let ended = self.ended.map(|ended| ended + KEY_LAG);
        let last = ended.or((!self.is_open).then(|| self.end()))?;
        Some(self.next_pressed.map_or(last, |next| next.min(last)))
    }

    /// Up to where this piece of it can go. If nobody told its end, it does not take the words of the
    /// next one, and it is not longer than any piece can be.
    fn find_end_of(&self, piece: &Piece) -> u64 {
        let longest = piece.from + RECENT as u64;
        let limit = self.next_pressed.unwrap_or(self.end()).min(longest);
        piece.to.unwrap_or(limit.min(self.end()))
    }
}

/// What the journal has of a recording.
pub struct Saved {
    pub samples: Vec<i16>,
    /// So many of them were put in front of the others, because it turned out to begin earlier.
    pub earlier: u64,
}

/// One piece of speech.
struct Piece {
    seg: SegId,
    /// Known once the machine wants its text.
    utt: Option<UttId>,
    from: u64,
    /// Nothing while it goes on.
    spoken_to: Option<u64>,
    /// With the silence after it, as far as it was heard. The next piece can follow at once.
    to: Option<u64>,
}

#[derive(Default)]
pub struct Recordings {
    /// What was heard last, whether or not it belongs to an utterance.
    recent: VecDeque<i16>,
    /// The position after it.
    end: u64,
    all: Vec<Recording>,
    pieces: Vec<Piece>,
    /// Where only a sound of GRUVE was heard.
    own_sounds: Vec<Range<u64>>,
    /// Where somebody dictated last. Nobody else needs to hear that, so silence takes its place.
    dictated: Range<u64>,
    /// The microphone is wanted for an utterance.
    is_hearing: bool,
}

impl Recordings {
    fn find(&self, utt: UttId) -> Option<&Recording> {
        self.all.iter().find(|recording| recording.utt == utt)
    }

    /// Behind everything that was recorded.
    pub fn find_end(&self) -> u64 {
        let ends = self.all.iter().map(Recording::end);
        ends.max().unwrap_or_default()
    }

    /// Nothing of what was heard before this position is known, except whole utterances.
    pub fn go_on_at(&mut self, sample: u64) {
        self.end = sample;
    }

    /// Takes back an utterance from before a restart. No more than what was recent when the key
    /// was pressed is in it, except what it turned out to lack later.
    pub fn restore(&mut self, utt: UttId, from: u64, pressed: u64, saved: Saved) {
        let oldest = pressed.saturating_sub(RECENT as u64);
        self.all.push(Recording {
            utt,
            first: from.clamp(oldest, pressed).saturating_sub(saved.earlier),
            pressed,
            next_pressed: None,
            ended: None,
            is_all_told: false,
            // Until the journal tells otherwise.
            is_open: true,
            samples: saved.samples,
        });
    }

    /// The key began the next recording at this sample.
    pub fn note_next(&mut self, pressed: u64) {
        for recording in &mut self.all {
            recording.next_pressed.get_or_insert(pressed);
        }
    }

    /// Returns what is new, and the utterances that it is recorded for. If samples are missing before
    /// these, silence takes their place, so that positions stay right.
    pub fn add(&mut self, from: u64, samples: &[i16]) -> (Vec<UttId>, Vec<i16>) {
        let known = self.end.saturating_sub(from) as usize;
        let mut samples = samples.get(known..).unwrap_or_default().to_vec();
        let gap = from.saturating_sub(self.end) as usize;
        for (position, sample) in (from.max(self.end)..).zip(&mut samples) {
            if self.dictated.contains(&position) {
                *sample = 0;
            }
        }

        self.end += (gap + samples.len()) as u64;
        // More silence than that would be forgotten at once.
        self.recent.extend(vec![0; gap.min(RECENT)]);
        self.recent.extend(&samples);
        let too_many = self.recent.len().saturating_sub(RECENT);
        self.recent.drain(..too_many);

        let mut open: Vec<&mut Recording> = self.all.iter_mut().filter(|it| it.is_open).collect();
        if open.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let mut new = vec![0; gap];
        new.extend(samples);
        for recording in &mut open {
            recording.samples.extend(&new);
        }
        (open.iter().map(|it| it.utt).collect(), new)
    }

    /// Only the start of this piece, for a local check while the person is
    /// still speaking. Do not pad it with anyone's words before the onset.
    pub fn prefix(&self, from: u64, until: u64) -> Option<Vec<i16>> {
        let oldest = self.end - self.recent.len() as u64;
        let end = until.min(self.end);
        if from < oldest || end < from + 12_000 {
            return None;
        }
        let mut pcm: Vec<_> = self
            .recent
            .range((from - oldest) as usize..(end - oldest) as usize)
            .copied()
            .collect();
        // A little trailing silence gives the decoder a clean boundary even
        // when the next word has begun. Never copy later words into the probe.
        pcm.resize(pcm.len() + 2_400, 0);
        Some(pcm)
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
        self.is_hearing = true;
        self.note_next(pressed);
        self.all.push(Recording {
            utt,
            first,
            pressed,
            next_pressed: None,
            ended: None,
            is_all_told: false,
            is_open: true,
            samples: samples.clone(),
        });
        samples
    }

    /// Somebody begins to dictate. Returns up to where the words can still be for GRUVE.
    pub fn begin_dictation(&mut self, newest: u64) -> u64 {
        let from = newest + KEY_LAG;
        self.dictated = from..u64::MAX;
        from
    }

    pub fn end_dictation(&mut self, newest: u64) {
        // While the microphone is closed, the next sample is already that of the next utterance.
        let lag = if self.is_hearing { KEY_LAG } else { 0 };
        self.dictated.end = newest + lag;
    }

    /// Where the words begin that are being dictated now.
    pub fn find_dictation(&self) -> Option<u64> {
        (self.dictated.end == u64::MAX).then_some(self.dictated.start)
    }

    pub fn is_dictated(&self, sample: u64) -> bool {
        self.dictated.contains(&sample)
    }

    /// Where the rest of a piece begins that goes on after a dictation, if somebody speaks at this
    /// sample. It is for GRUVE only from the key press on. Before that it is the last word they
    /// dictate.
    pub fn find_rest(&self, sample: u64) -> Option<u64> {
        let pressed = self.all.last()?.pressed;
        let from = pressed.max(self.dictated.end);
        (pressed >= self.dictated.start && sample >= from).then_some(from)
    }

    pub fn note_ended(&mut self, utt: UttId, at: u64) {
        if let Some(recording) = self.all.iter_mut().find(|it| it.utt == utt) {
            recording.ended = Some(at);
        }
    }

    pub fn note_reopened(&mut self, utt: UttId) {
        if let Some(recording) = self.all.iter_mut().find(|it| it.utt == utt) {
            (recording.ended, recording.is_all_told) = (None, false);
        }
    }

    /// The microphone is closed.
    pub fn stop(&mut self) {
        self.is_hearing = false;
        if self.find_dictation().is_none() {
            self.dictated.end = self.dictated.end.min(self.end);
        }
        for recording in &mut self.all {
            recording.is_open = false;
        }
    }

    /// Ends the recordings that the next one has followed, once the last word that began before that
    /// is over. All speech that began before the sample `told_until` is known.
    pub fn close_finished(&mut self, told_until: u64) {
        for recording in self.all.iter_mut().filter(|it| it.is_open) {
            let last_beginning = recording.find_last_beginning();
            recording.is_all_told |= last_beginning.is_some_and(|it| told_until >= it);
            let Some(next) = recording.next_pressed else {
                continue;
            };
            let end = recording.end();
            let is_going_on = |it: &Piece| match it.to {
                Some(to) => to > end,
                None => it.from + RECENT as u64 > end,
            };
            let goes_on = |it: &Piece| it.from < next && is_going_on(it);
            let is_told = told_until >= last_beginning.unwrap_or_default().max(next);
            if is_told && !self.pieces.iter().any(goes_on) {
                recording.is_open = false;
            }
        }
    }

    pub fn forget(&mut self, utt: UttId) {
        self.all.retain(|recording| recording.utt != utt);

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

    pub fn note_piece(&mut self, seg: SegId, from: u64, utt: Option<UttId>) {
        self.pieces.push(Piece {
            seg,
            utt,
            from,
            spoken_to: None,
            to: None,
        });
    }

    /// Somebody can have begun before the key was pressed, although it is only told now. Returns what
    /// the newest recording lacked of that.
    pub fn note_start(&mut self, seg: SegId, from: u64) -> Option<(UttId, Vec<i16>)> {
        self.note_piece(seg, from, None);
        let oldest = self.end - self.recent.len() as u64;
        let from = from.max(oldest);
        let newest = self.all.last_mut()?;
        if from >= newest.first {
            return None;
        }
        let missing = (from - oldest) as usize..(newest.first - oldest) as usize;
        let samples: Vec<i16> = self.recent.range(missing).copied().collect();
        newest.samples.splice(..0, samples.iter().copied());
        newest.first = from;
        Some((newest.utt, samples))
    }

    pub fn note_owner(&mut self, seg: SegId, utt: UttId) {
        if let Some(piece) = self.pieces.iter_mut().find(|piece| piece.seg == seg) {
            piece.utt = Some(utt);
        }
    }

    /// `heard_until` is where the microphone was when somebody told that it had ended. It can turn out
    /// that it was over before the key was pressed. Then it is no part of what the key began, although
    /// it seemed to go on.
    pub fn note_end(&mut self, seg: SegId, to: u64, heard_until: u64) {
        if let Some(piece) = self.pieces.iter_mut().find(|piece| piece.seg == seg) {
            piece.spoken_to = Some(to);
            piece.to = Some((to + SILENCE_AFTER).min(heard_until).max(to));
            let owner = self.all.iter().find(|it| Some(it.utt) == piece.utt);
            if owner.is_some_and(|it| to <= it.pressed) {
                piece.utt = None;
            }
        }
    }

    /// No utterance will claim this private piece. Keep only the rolling
    /// buffer needed by the microphone, never a recording of the room.
    pub fn discard_piece(&mut self, seg: SegId) {
        self.pieces
            .retain(|piece| piece.seg != seg || piece.utt.is_some());
    }

    pub fn has_piece(&self, seg: SegId) -> bool {
        self.pieces.iter().any(|piece| piece.seg == seg)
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
    /// say where they are. If somebody can have spoken before its end without being told of, it goes
    /// on until there. What was over before the key was pressed is no part of it, also if nobody
    /// knew that yet when the recording began. Neither is what belongs to another one.
    pub fn find_speech(&self, utt: UttId) -> Option<Range<u64>> {
        let recording = self.find(utt)?;
        let end = recording.end();
        // The newest samples can still be on their way.
        let last = match recording.is_open {
            true => u64::MAX,
            false => end,
        };
        let last = recording.next_pressed.map_or(last, |next| next.min(last));
        let is_inside = |piece: &&Piece| match piece.utt {
            Some(owner) => owner == utt,
            None => {
                let is_over = piece.spoken_to.is_some_and(|to| to <= recording.pressed);
                piece.from < last && !is_over
            }
        };
        let pieces: Vec<&Piece> = self.pieces.iter().filter(is_inside).collect();
        let from = pieces.iter().map(|piece| piece.from).min();
        let to = pieces
            .iter()
            .map(|piece| recording.find_end_of(piece))
            .max();
        let last_beginning = recording.find_last_beginning();
        let untold = last_beginning.filter(|_| !recording.is_all_told);
        let all = recording.next_pressed.map_or(end, |next| next.min(end));
        let to = to.max(untold).or(last_beginning).unwrap_or(all);
        Some(from.unwrap_or(recording.pressed)..to)
    }

    /// Whether all of this has been recorded, or never will be.
    pub fn is_there(&self, utt: UttId, stretch: &Range<u64>) -> bool {
        self.find(utt)
            .is_none_or(|it| !it.is_open || it.end() >= stretch.end)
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
        let lacking = self.find_lacking_silence(stretch.end);
        samples.extend(vec![0; lacking as usize]);
        Some(samples)
    }

    /// How much silence was not heard after the piece that ends here.
    fn find_lacking_silence(&self, end: u64) -> u64 {
        let ending = self.pieces.iter().filter(|piece| piece.to == Some(end));
        let heard = ending.filter_map(|piece| Some(end - piece.spoken_to?));
        let lacking = heard.map(|heard| SILENCE_AFTER.saturating_sub(heard));
        lacking.max().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UTT: UttId = UttId(1);
    const SECOND_UTT: UttId = UttId(2);
    const SECOND: u64 = SAMPLE_RATE as u64;

    /// Samples that say where they are, in hundredths of a second.
    fn hear(recordings: &mut Recordings, from: u64, to: u64) -> (Vec<UttId>, Vec<i16>) {
        let samples: Vec<i16> = (from..to).map(|at| (at / 160) as i16 + 1).collect();
        recordings.add(from, &samples)
    }

    #[test]
    fn an_utterance_can_begin_in_the_past() {
        let mut recordings = Recordings::default();
        assert_eq!(hear(&mut recordings, 0, 2 * SECOND).0, []);
        let before = recordings.begin(UTT, SECOND, 2 * SECOND);
        assert_eq!((before.len() as u64, before[0]), (SECOND, 101));

        let (utterances, new) = hear(&mut recordings, 2 * SECOND, 3 * SECOND);
        assert_eq!((utterances, new[0]), (vec![UTT], 201));
        recordings.stop();
        assert_eq!(hear(&mut recordings, 3 * SECOND, 4 * SECOND).0, []);

        let all = recordings.copy(UTT, &(0..9 * SECOND)).unwrap();
        assert_eq!(all.len() as u64, 2 * SECOND);
        assert_eq!((all[0], all[all.len() - 1]), (101, 300));
    }

    /// Somebody can have begun to speak just before GRUVE died, and nobody was told of it.
    #[test]
    fn a_recording_that_was_cut_off_goes_on_to_its_last_sample() {
        let mut recordings = Recordings::default();
        let saved = Saved {
            samples: vec![1; 3 * SECOND as usize],
            earlier: 0,
        };
        recordings.restore(UTT, 0, 0, saved);
        recordings.note_piece(SegId(1), 0, Some(UTT));
        recordings.note_end(SegId(1), SECOND, 2 * SECOND);
        recordings.stop();
        assert_eq!(recordings.find_end(), 3 * SECOND);
        assert_eq!(recordings.find_speech(UTT), Some(0..3 * SECOND));

        recordings.go_on_at(3 * SECOND);
        recordings.begin(SECOND_UTT, 4 * SECOND, 4 * SECOND);
        assert_eq!(recordings.find_speech(UTT), Some(0..3 * SECOND));
    }

    #[test]
    fn positions_stay_right_when_samples_are_missing_or_come_twice() {
        let mut recordings = Recordings::default();
        recordings.begin(UTT, 0, 0);
        hear(&mut recordings, 0, SECOND);
        hear(&mut recordings, SECOND / 2, 2 * SECOND);
        let (_, new) = hear(&mut recordings, 3 * SECOND, 4 * SECOND);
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
        recordings.note_end(SegId(1), 3 * SECOND, u64::MAX);
        recordings.note_start(SegId(2), 5 * SECOND);
        recordings.note_end(SegId(2), 10 * SECOND, u64::MAX);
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

        recordings.note_end(SegId(1), 5 * SECOND, u64::MAX);
        let nothing = 5 * SECOND..10 * SECOND;
        assert_eq!(recordings.find_speech(UTT), Some(nothing));
        recordings.note_start(SegId(2), 6 * SECOND);
        recordings.note_end(SegId(2), 7 * SECOND, u64::MAX);
        let second = 6 * SECOND..7 * SECOND + SILENCE_AFTER;
        assert_eq!(recordings.find_speech(UTT), Some(second));

        // A moment longer, and the sentence went on.
        recordings.note_end(SegId(1), 5 * SECOND + 1, u64::MAX);
        assert_eq!(recordings.find_speech(UTT).unwrap().start, SECOND);
    }

    #[test]
    fn a_recording_begins_earlier_once_somebody_tells_of_a_word_before_the_key() {
        let mut recordings = Recordings::default();
        hear(&mut recordings, 0, 5 * SECOND);
        recordings.begin(UTT, 5 * SECOND, 5 * SECOND);
        hear(&mut recordings, 5 * SECOND, 6 * SECOND);
        let (utt, before) = recordings.note_start(SegId(1), 4 * SECOND).unwrap();
        assert_eq!((utt, before.len() as u64), (UTT, SECOND));
        assert_eq!((before[0], before[before.len() - 1]), (401, 500));
        // Another one behind it lacks nothing.
        assert_eq!(recordings.note_start(SegId(2), 9 * SECOND / 2), None);

        recordings.note_end(SegId(1), 6 * SECOND, u64::MAX);
        let speech = recordings.find_speech(UTT).unwrap();
        assert_eq!(speech.start, 4 * SECOND);
        let all = recordings.copy(UTT, &speech).unwrap();
        assert_eq!((all[0], all[SECOND as usize]), (401, 501));

        // Nobody has the sound from so long ago.
        hear(&mut recordings, 6 * SECOND, 100 * SECOND);
        recordings.begin(SECOND_UTT, 100 * SECOND, 100 * SECOND);
        let (utt, before) = recordings.note_start(SegId(3), SECOND).unwrap();
        assert_eq!((utt, before.len()), (SECOND_UTT, RECENT));
    }

    #[test]
    fn a_recording_goes_on_until_its_own_last_word_is_over() {
        let mut recordings = Recordings::default();
        recordings.begin(UTT, 0, 0);
        hear(&mut recordings, 0, 5 * SECOND);
        recordings.note_start(SegId(1), 4 * SECOND);
        recordings.begin(SECOND_UTT, 5 * SECOND, 5 * SECOND);
        recordings.close_finished(5 * SECOND);
        let (utterances, _) = hear(&mut recordings, 5 * SECOND, 6 * SECOND);
        assert_eq!(utterances, [UTT, SECOND_UTT]);

        recordings.note_end(SegId(1), 6 * SECOND, u64::MAX);
        recordings.note_owner(SegId(1), UTT);
        recordings.note_start(SegId(2), 13 * SECOND / 2);
        recordings.close_finished(6 * SECOND);
        let speech = 4 * SECOND..6 * SECOND + SILENCE_AFTER;
        assert_eq!(recordings.find_speech(UTT), Some(speech.clone()));
        assert!(!recordings.is_there(UTT, &speech));

        hear(&mut recordings, 6 * SECOND, 7 * SECOND);
        recordings.close_finished(7 * SECOND);
        let (utterances, _) = hear(&mut recordings, 7 * SECOND, 8 * SECOND);
        assert_eq!(utterances, [SECOND_UTT]);
        assert!(recordings.is_there(UTT, &speech));
        let length = speech.end - speech.start;
        assert_eq!(recordings.copy(UTT, &speech).unwrap().len() as u64, length);

        // The other one has only its own words, although it heard the others too.
        recordings.note_end(SegId(2), 7 * SECOND, u64::MAX);
        let second = 13 * SECOND / 2..7 * SECOND + SILENCE_AFTER;
        assert_eq!(recordings.find_speech(SECOND_UTT), Some(second));
        assert_eq!(recordings.find_speech(UTT), Some(speech));
    }

    #[test]
    fn a_recording_stays_open_until_everything_before_the_next_key_is_told() {
        let mut recordings = Recordings::default();
        recordings.begin(UTT, 0, 0);
        hear(&mut recordings, 0, 5 * SECOND);
        recordings.begin(SECOND_UTT, 5 * SECOND, 5 * SECOND);
        recordings.close_finished(5 * SECOND - 1);
        let (utterances, _) = hear(&mut recordings, 5 * SECOND, 6 * SECOND);
        assert_eq!(utterances, [UTT, SECOND_UTT]);
        // Without a word in it, the sound of the next one is no part of it.
        assert_eq!(recordings.find_speech(UTT), Some(0..5 * SECOND));
        recordings.close_finished(5 * SECOND);
        let (utterances, _) = hear(&mut recordings, 6 * SECOND, 7 * SECOND);
        assert_eq!(utterances, [SECOND_UTT]);
        recordings.begin(UttId(3), 7 * SECOND, 7 * SECOND);
        assert_eq!(recordings.find_speech(UTT), Some(0..5 * SECOND));
    }

    #[test]
    fn a_recording_goes_on_to_its_end_if_the_listener_falls_silent() {
        let mut recordings = Recordings::default();
        recordings.begin(UTT, 0, 0);
        recordings.note_start(SegId(1), SECOND);
        recordings.note_end(SegId(1), 2 * SECOND, u64::MAX);
        hear(&mut recordings, 0, 5 * SECOND);
        recordings.note_ended(UTT, 5 * SECOND);
        // Somebody can have spoken before the key without being told of.
        recordings.close_finished(5 * SECOND + KEY_LAG - 1);
        let everything = SECOND..5 * SECOND + KEY_LAG;
        assert_eq!(recordings.find_speech(UTT), Some(everything.clone()));
        assert!(!recordings.is_there(UTT, &everything));
        hear(&mut recordings, 5 * SECOND, 6 * SECOND);
        assert!(recordings.is_there(UTT, &everything));

        let mut told = Recordings::default();
        told.begin(UTT, 0, 0);
        hear(&mut told, 0, 5 * SECOND);
        told.note_ended(UTT, 5 * SECOND);
        // Without a word, it is what lies between the two key presses.
        told.close_finished(5 * SECOND + KEY_LAG);
        hear(&mut told, 5 * SECOND, 9 * SECOND);
        assert_eq!(told.find_speech(UTT), Some(0..5 * SECOND + KEY_LAG));
        told.note_start(SegId(1), SECOND);
        told.note_end(SegId(1), 2 * SECOND, u64::MAX);
        let words = SECOND..2 * SECOND + SILENCE_AFTER;
        assert_eq!(told.find_speech(UTT), Some(words));

        // Whoever goes on makes it longer.
        told.note_reopened(UTT);
        told.note_ended(UTT, 9 * SECOND);
        assert_eq!(told.find_speech(UTT), Some(SECOND..9 * SECOND + KEY_LAG));
    }

    #[test]
    fn a_recording_stays_open_until_everything_before_its_own_end_is_told() {
        let mut recordings = Recordings::default();
        recordings.begin(UTT, 0, 0);
        hear(&mut recordings, 0, 5 * SECOND);
        recordings.note_ended(UTT, 5 * SECOND);
        // What begins after that is a part of the next one.
        let next = 5 * SECOND + KEY_LAG / 2;
        recordings.begin(SECOND_UTT, next, next);
        recordings.close_finished(next - 1);
        let (utterances, _) = hear(&mut recordings, 5 * SECOND, 6 * SECOND);
        assert_eq!(utterances, [UTT, SECOND_UTT]);
        recordings.close_finished(next);
        let (utterances, _) = hear(&mut recordings, 6 * SECOND, 7 * SECOND);
        assert_eq!(utterances, [SECOND_UTT]);
    }

    #[test]
    fn a_recording_goes_no_further_than_where_the_next_one_begins() {
        let mut recordings = Recordings::default();
        recordings.begin(UTT, 0, 0);
        hear(&mut recordings, 0, 5 * SECOND);
        recordings.note_ended(UTT, 5 * SECOND);
        let next = 5 * SECOND + KEY_LAG / 2;
        recordings.begin(SECOND_UTT, next, next);
        hear(&mut recordings, 5 * SECOND, 6 * SECOND);
        assert_eq!(recordings.find_speech(UTT), Some(0..next));
        recordings.note_start(SegId(1), SECOND);
        recordings.note_end(SegId(1), 2 * SECOND, u64::MAX);
        // The listener may have told of everything, or not.
        assert_eq!(recordings.find_speech(UTT), Some(SECOND..next));
        // The last word can have begun before that and still be going on.
        recordings.note_start(SegId(2), 5 * SECOND);
        recordings.note_owner(SegId(2), UTT);
        recordings.note_end(SegId(2), 6 * SECOND, u64::MAX);
        let words = SECOND..6 * SECOND + SILENCE_AFTER;
        assert_eq!(recordings.find_speech(UTT), Some(words));
    }

    #[test]
    fn nothing_is_told_any_more_once_the_microphone_is_lost() {
        let mut recordings = Recordings::default();
        recordings.begin(UTT, 0, 0);
        recordings.note_start(SegId(1), SECOND);
        recordings.note_end(SegId(1), 2 * SECOND, u64::MAX);
        hear(&mut recordings, 0, 5 * SECOND);
        recordings.note_ended(UTT, 5 * SECOND);
        recordings.stop();
        hear(&mut recordings, 20 * SECOND, 21 * SECOND);
        recordings.close_finished(21 * SECOND);
        let everything = recordings.find_speech(UTT).unwrap();
        assert_eq!(everything, SECOND..5 * SECOND + KEY_LAG);
        let samples = recordings.copy(UTT, &everything).unwrap();
        assert_eq!(samples.len() as u64, 4 * SECOND);
    }

    #[test]
    fn a_word_whose_end_nobody_tells_does_not_go_on_for_ever() {
        let mut recordings = Recordings::default();
        recordings.begin(UTT, 0, 0);
        hear(&mut recordings, 0, 5 * SECOND);
        recordings.note_start(SegId(1), 4 * SECOND);
        recordings.note_owner(SegId(1), UTT);
        recordings.note_ended(UTT, 5 * SECOND);
        hear(&mut recordings, 5 * SECOND, 8 * SECOND);
        assert_eq!(recordings.find_speech(UTT).unwrap().end, 8 * SECOND);

        // It does not take the words of the next one.
        recordings.begin(SECOND_UTT, 8 * SECOND, 8 * SECOND);
        hear(&mut recordings, 8 * SECOND, 30 * SECOND);
        recordings.close_finished(30 * SECOND);
        let speech = recordings.find_speech(UTT);
        assert_eq!(speech, Some(4 * SECOND..8 * SECOND));
        // But if somebody tells its end after all, it has everything.
        let (utterances, _) = hear(&mut recordings, 30 * SECOND, 31 * SECOND);
        assert_eq!(utterances, [UTT, SECOND_UTT]);
        recordings.note_end(SegId(1), 9 * SECOND, u64::MAX);
        let all = 4 * SECOND..9 * SECOND + SILENCE_AFTER;
        assert_eq!(recordings.find_speech(UTT), Some(all));

        let mut alone = Recordings::default();
        alone.begin(UTT, 0, 0);
        alone.note_start(SegId(1), 0);
        hear(&mut alone, 0, 100 * SECOND);
        assert_eq!(alone.find_speech(UTT), Some(0..RECENT as u64));
        alone.begin(SECOND_UTT, 100 * SECOND, 100 * SECOND);
        alone.close_finished(100 * SECOND);
        let (utterances, _) = hear(&mut alone, 100 * SECOND, 101 * SECOND);
        assert_eq!(utterances, [SECOND_UTT]);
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
    fn a_piece_does_not_take_words_of_the_next_one_that_follows_at_once() {
        let mut recordings = Recordings::default();
        recordings.begin(UTT, 0, 0);
        hear(&mut recordings, 0, 3 * SECOND);
        recordings.note_start(SegId(1), 0);
        // It was cut because it was so long.
        recordings.note_end(SegId(1), 2 * SECOND, 2 * SECOND);
        recordings.note_start(SegId(2), 2 * SECOND);
        let first = recordings.find_piece(SegId(1)).unwrap();
        assert_eq!(first, 0..2 * SECOND);
        // The recogniser still gets its silence.
        let samples = recordings.copy(UTT, &first).unwrap();
        assert_eq!(samples.len() as u64, 2 * SECOND + SILENCE_AFTER);
        let words = samples.iter().filter(|sample| **sample != 0).count();
        assert_eq!(words as u64, 2 * SECOND);
    }

    #[test]
    fn what_is_dictated_is_not_recorded() {
        let mut recordings = Recordings::default();
        recordings.begin(UTT, 0, 0);
        hear(&mut recordings, 0, SECOND);
        assert_eq!(recordings.begin_dictation(SECOND), SECOND + KEY_LAG);
        hear(&mut recordings, SECOND, 2 * SECOND);
        recordings.end_dictation(2 * SECOND);
        hear(&mut recordings, 2 * SECOND, 3 * SECOND);
        let samples = recordings.copy(UTT, &(0..3 * SECOND)).unwrap();
        let is_silent = |at: u64| samples[at as usize] == 0;
        let (from, to) = (SECOND + KEY_LAG, 2 * SECOND + KEY_LAG);
        assert!(!is_silent(from - 1) && is_silent(from));
        assert!(is_silent(to - 1) && !is_silent(to));
        // An utterance that begins in the past does not get it either.
        let before = recordings.begin(SECOND_UTT, SECOND, 3 * SECOND);
        assert_eq!(before[SECOND as usize / 2], 0);
    }

    #[test]
    fn a_dictation_takes_nothing_from_the_next_utterance() {
        for is_dictating_longer in [true, false] {
            let mut recordings = Recordings::default();
            recordings.begin(UTT, 0, 0);
            hear(&mut recordings, 0, SECOND);
            recordings.begin_dictation(SECOND);
            hear(&mut recordings, SECOND, 2 * SECOND);
            if is_dictating_longer {
                recordings.stop();
                recordings.end_dictation(2 * SECOND);
            } else {
                recordings.end_dictation(2 * SECOND);
                recordings.stop();
            }
            // Its microphone counts on where the last one was closed.
            recordings.begin(SECOND_UTT, 2 * SECOND, 2 * SECOND);
            hear(&mut recordings, 2 * SECOND, 3 * SECOND);
            let samples = recordings.copy(SECOND_UTT, &(2 * SECOND..3 * SECOND));
            assert!(samples.unwrap().iter().all(|sample| *sample != 0));
        }
    }

    #[test]
    fn nothing_is_left_of_a_forgotten_utterance() {
        let mut recordings = Recordings::default();
        recordings.begin(UTT, 0, 0);
        hear(&mut recordings, 0, SECOND);
        recordings.note_start(SegId(1), 0);
        recordings.note_end(SegId(1), SECOND / 2, u64::MAX);
        recordings.note_own_sound(0..10);
        hear(&mut recordings, 100 * SECOND, 101 * SECOND);
        recordings.forget(UTT);
        assert_eq!(recordings.copy(UTT, &(0..SECOND)), None);
        assert_eq!(recordings.find_piece(SegId(1)), None);
        assert!(recordings.own_sounds.is_empty());
        assert_eq!(hear(&mut recordings, 101 * SECOND, 102 * SECOND).0, []);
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
            let earlier = 0;
            restored.restore(UttId(1), from, pressed, Saved { samples, earlier });
            assert_eq!(restored.copy(UttId(1), &everything).map(|it| it.len()), {
                recordings.copy(UttId(1), &everything).map(|it| it.len())
            });
            // The words that it began with seem to go on, and then they were over before the key.
            let find_start = |it: &Recordings| it.find_speech(UttId(1)).unwrap().start;
            for (to, start) in [(pressed + 1, from), (pressed, pressed)] {
                for it in [&mut recordings, &mut restored] {
                    it.note_piece(SegId(1), from, None);
                    it.note_end(SegId(1), to, u64::MAX);
                    assert_eq!(find_start(it), start);
                    it.pieces.clear();
                }
            }
        }
    }

    #[test]
    fn a_recording_that_got_an_earlier_beginning_has_its_old_place() {
        let mut recordings = Recordings::default();
        hear(&mut recordings, 0, 5 * SECOND);
        let mut samples = recordings.begin(UTT, 5 * SECOND, 5 * SECOND);
        let (_, before) = recordings.note_start(SegId(1), 4 * SECOND).unwrap();
        samples.extend(hear(&mut recordings, 5 * SECOND, 7 * SECOND).1);

        let mut restored = Recordings::default();
        let earlier = before.len() as u64;
        let samples = [before, samples].concat();
        restored.restore(UTT, 5 * SECOND, 5 * SECOND, Saved { samples, earlier });
        restored.note_next(6 * SECOND);
        restored.note_piece(SegId(1), 4 * SECOND, Some(UTT));
        restored.note_piece(SegId(2), 5 * SECOND, Some(SECOND_UTT));
        // Not over before the key was pressed.
        let end = 5 * SECOND + 1;
        for seg in [SegId(1), SegId(2)] {
            restored.note_end(seg, end, u64::MAX);
        }
        // Another order can have words in the same sound.
        let speech = 4 * SECOND..end + SILENCE_AFTER;
        assert_eq!(restored.find_speech(UTT), Some(speech.clone()));
        assert_eq!(restored.copy(UTT, &speech), recordings.copy(UTT, &speech));
        restored.pieces.clear();
        assert_eq!(restored.find_speech(UTT), Some(5 * SECOND..6 * SECOND));
    }
}
