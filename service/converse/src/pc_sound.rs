//! Whether this PC played something while a piece of speech was heard. If not, a person said it.

use std::ops::Range;

use gruve_events::Witness;

/// That a sound begins is told up to this many samples after it can be heard: 0.2 seconds. Its end is
/// always told late enough.
const TOLD_AFTER: u64 = 3_200;

struct Change {
    sample: u64,
    /// Nothing if nobody can tell.
    is_playing: Option<bool>,
}

/// What `hear/media` told, by the position of the microphone at that moment.
#[derive(Default)]
pub struct PcSound {
    changes: Vec<Change>,
}

impl PcSound {
    pub fn note(&mut self, sample: u64, is_playing: Option<bool>) {
        self.changes.push(Change { sample, is_playing });
    }

    /// GRUVE's own sounds and voice do not count here. The machine knows about those.
    pub fn judge(&self, stretch: &Range<u64>) -> Witness {
        let until = stretch.end + TOLD_AFTER;
        let heard = self.changes.iter().filter(|it| it.sample <= until);
        // While the microphone is closed, its position stands still, and only the last one counts.
        let is_before = |it: &&Change| it.sample <= stretch.start;
        let before = heard.clone().rfind(is_before);
        let during = heard.filter(|it| it.sample > stretch.start);
        let is_silent = |it: &Change| it.is_playing == Some(false);
        match before.is_some_and(is_silent) && during.into_iter().all(is_silent) {
            true => Witness::Clear,
            // What it played was not compared with the words yet.
            false => Witness::Unknown,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn judge(changes: &[(u64, Option<bool>)]) -> Witness {
        let mut sound = PcSound::default();
        for (sample, is_playing) in changes {
            sound.note(*sample, *is_playing);
        }
        sound.judge(&(50_000..80_000))
    }

    #[test]
    fn only_words_in_silence_are_surely_from_a_person() {
        let (silent, playing) = (Some(false), Some(true));

        assert_eq!(judge(&[(0, silent)]), Witness::Clear);
        assert_eq!(judge(&[(0, playing), (40_000, silent)]), Witness::Clear);
        assert_eq!(judge(&[(0, silent), (90_000, playing)]), Witness::Clear);
        // A closed microphone heard nothing of this.
        assert_eq!(
            judge(&[(50_000, playing), (50_000, silent)]),
            Witness::Clear
        );

        assert_eq!(judge(&[(0, playing)]), Witness::Unknown);
        assert_eq!(judge(&[(0, playing), (60_000, silent)]), Witness::Unknown);
        assert_eq!(judge(&[(0, silent), (60_000, playing)]), Witness::Unknown);
        let short = [(0, silent), (55_000, playing), (70_000, silent)];
        assert_eq!(judge(&short), Witness::Unknown);
        // It can have begun before the end.
        assert_eq!(judge(&[(0, silent), (82_000, playing)]), Witness::Unknown);
    }

    #[test]
    fn without_anybody_who_tells_nothing_is_certain() {
        assert_eq!(judge(&[]), Witness::Unknown);
        assert_eq!(judge(&[(60_000, Some(false))]), Witness::Unknown);
        assert_eq!(judge(&[(0, Some(false)), (60_000, None)]), Witness::Unknown);
    }
}
