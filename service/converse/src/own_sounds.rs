//! Tells speech from GRUVE's own sounds in the microphone.
//!
//! A sound from the speaker can look like speech to the listener, and the recogniser even finds
//! words in some. The mixer knows when each was heard, so whatever lies within one is left out.

use gruve_events::Cue;

/// The listener counts a moment before a sound as part of it.
const BEFORE_MS: u64 = 150;
/// A room goes on sounding for a while.
const AFTER_MS: u64 = 300;
/// How long a sound can take from the request to its end. One that was left out never ends.
const LONGEST_MS: u64 = 2_500;
/// Speech is told to have ended up to this long after its end.
const NOTICED_AFTER_MS: u64 = 1_000;
/// How long a sound is remembered after its end: as long as speech can go on.
const REMEMBERED_MS: u64 = 30_000;

struct Asked {
    cue: Cue,
    asked_by: u64,
    at_ms: u64,
}

/// From the first sample to the last.
#[derive(Clone, Copy)]
struct Sounded {
    start_ms: u64,
    end_ms: u64,
}

/// Something that the listener takes for speech.
#[derive(Clone, Copy, Debug)]
pub struct Stretch {
    pub start_ms: u64,
    /// Somebody was surely still speaking then.
    pub spoken_until_ms: u64,
    /// Nothing while it goes on.
    pub end_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Speech,
    OwnSound,
    /// Nobody can tell yet.
    Unclear,
}

#[derive(Default)]
pub struct OwnSounds {
    asked: Vec<Asked>,
    /// In the order in which they were heard.
    sounded: Vec<Sounded>,
}

impl OwnSounds {
    pub fn ask(&mut self, cue: Cue, asked_by: u64, now_ms: u64) {
        self.asked.push(Asked {
            cue,
            asked_by,
            at_ms: now_ms,
        });
    }

    /// It was played, or never will be.
    pub fn end(&mut self, cue: Cue, asked_by: u64) {
        let is_it = |asked: &Asked| asked.cue == cue && asked.asked_by == asked_by;
        if let Some(place) = self.asked.iter().position(is_it) {
            self.asked.remove(place);
        }
    }

    pub fn note_heard(&mut self, cue: Cue, asked_by: u64, start_ms: u64, end_ms: u64) {
        self.end(cue, asked_by);
        self.sounded
            .retain(|sound| sound.end_ms + REMEMBERED_MS > end_ms);
        self.sounded.push(Sounded { start_ms, end_ms });
    }

    /// The end of the sound during which this began, echo included. Sounds that follow each other
    /// closely count as one.
    fn find_limit(&self, start_ms: u64) -> Option<u64> {
        let mut limit = None;
        for sound in &self.sounded {
            let begins = sound.start_ms.saturating_sub(BEFORE_MS);
            let ends = sound.end_ms + AFTER_MS;
            if (begins..=ends).contains(&start_ms) || limit.is_some_and(|it| begins <= it) {
                limit = limit.max(Some(ends));
            }
        }
        limit
    }

    pub fn judge(&self, stretch: Stretch, now_ms: u64) -> Verdict {
        let limit = self.find_limit(stretch.start_ms);
        let reached_ms = stretch.end_ms.unwrap_or(stretch.spoken_until_ms);
        // A sound whose times are not known yet could explain it.
        let may_be_asked = self.asked.iter().any(|asked| {
            let is_early_enough = asked.at_ms <= reached_ms + BEFORE_MS;
            let begins_during = stretch.start_ms + BEFORE_MS >= asked.at_ms;
            let follows = limit.is_some_and(|it| asked.at_ms <= it + BEFORE_MS);
            now_ms < asked.at_ms + LONGEST_MS && is_early_enough && (begins_during || follows)
        });

        match (limit, stretch.end_ms) {
            (Some(limit), Some(end_ms)) if end_ms <= limit => Verdict::OwnSound,
            _ if may_be_asked => Verdict::Unclear,
            (Some(limit), None)
                if stretch.spoken_until_ms <= limit && now_ms <= limit + NOTICED_AFTER_MS =>
            {
                Verdict::Unclear
            }
            _ => Verdict::Speech,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CUE: Cue = Cue::Listening;

    /// One sound from 1,000 to 1,400 ms.
    fn after_a_sound() -> OwnSounds {
        let mut sounds = OwnSounds::default();
        sounds.ask(CUE, 7, 990);
        sounds.note_heard(CUE, 7, 1_000, 1_400);
        sounds
    }

    fn ended(start_ms: u64, end_ms: u64) -> Stretch {
        Stretch {
            start_ms,
            spoken_until_ms: start_ms,
            end_ms: Some(end_ms),
        }
    }

    fn going_on(start_ms: u64, spoken_until_ms: u64) -> Stretch {
        Stretch {
            start_ms,
            spoken_until_ms,
            end_ms: None,
        }
    }

    #[test]
    fn what_lies_within_a_sound_is_the_sound() {
        let sounds = after_a_sound();
        assert_eq!(sounds.judge(ended(850, 1_700), 2_500), Verdict::OwnSound);
        assert_eq!(sounds.judge(ended(1_450, 1_600), 2_500), Verdict::OwnSound);
        assert_eq!(sounds.judge(ended(849, 1_600), 2_500), Verdict::Speech);
        assert_eq!(sounds.judge(ended(1_100, 1_701), 2_500), Verdict::Speech);
        assert_eq!(sounds.judge(ended(5_000, 5_100), 6_000), Verdict::Speech);
    }

    #[test]
    fn speech_outlasts_a_sound() {
        let sounds = after_a_sound();
        assert_eq!(
            sounds.judge(going_on(1_100, 1_600), 1_700),
            Verdict::Unclear
        );
        assert_eq!(sounds.judge(going_on(1_100, 1_701), 1_800), Verdict::Speech);
        // Its end would have been told by now.
        assert_eq!(sounds.judge(going_on(1_100, 1_600), 2_701), Verdict::Speech);
        assert_eq!(sounds.judge(going_on(1_800, 1_800), 1_900), Verdict::Speech);
    }

    #[test]
    fn a_sound_that_still_plays_is_waited_for() {
        let mut sounds = OwnSounds::default();
        sounds.ask(CUE, 7, 1_000);
        assert_eq!(sounds.judge(ended(1_050, 1_400), 2_200), Verdict::Unclear);
        assert_eq!(sounds.judge(ended(700, 1_100), 1_900), Verdict::Speech);

        sounds.note_heard(CUE, 7, 1_020, 1_300);
        assert_eq!(sounds.judge(ended(1_050, 1_400), 2_250), Verdict::OwnSound);
    }

    #[test]
    fn a_sound_that_was_left_out_holds_nothing_back() {
        let mut sounds = OwnSounds::default();
        sounds.ask(CUE, 7, 1_000);
        assert_eq!(sounds.judge(ended(1_050, 1_400), 3_500), Verdict::Speech);
        sounds.end(CUE, 7);
        assert_eq!(sounds.judge(ended(1_050, 1_400), 2_200), Verdict::Speech);
    }

    #[test]
    fn two_sounds_in_a_row_are_one() {
        let mut sounds = after_a_sound();
        assert_eq!(sounds.judge(ended(900, 2_000), 2_800), Verdict::Speech);
        sounds.ask(Cue::Sent, 8, 1_700);
        assert_eq!(sounds.judge(ended(900, 2_000), 2_800), Verdict::Unclear);
        sounds.note_heard(Cue::Sent, 8, 1_750, 1_900);
        assert_eq!(sounds.judge(ended(900, 2_000), 2_800), Verdict::OwnSound);
    }
}
