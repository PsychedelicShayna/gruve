//! The second of the local checks: the recogniser that also writes the text listens to the last
//! moments again. The phrase must be among its words.

use std::time::{Duration, Instant};

use gruve_events::Phrase;

use crate::{
    SAMPLE_RATE,
    words::{Around, find_phrase},
};

/// After the spotter noticed the phrase. A later answer would make GRUVE listen when nobody expects
/// it any more.
const LONGEST_WAIT: Duration = Duration::from_millis(1500);

/// How much more of the sound a second question should contain.
pub const AGAIN_AFTER: Duration = Duration::from_millis(300);

/// Only this much sound before the hit can confirm it, long enough for both phrases, spoken slowly.
/// Of a whole sentence a recogniser may write down no more than an earlier call, and then nobody can
/// tell that it missed the later one. A short piece is also heard sooner, and better while other
/// people talk.
const CLOSE: usize = SAMPLE_RATE as usize * 3 / 2;

/// Why something that sounded like a wake phrase is none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dropped {
    /// The recogniser heard other words.
    NotSaid,
    TooLate,
    /// The recogniser is broken.
    NoAnswer,
}

/// `heard` is the sentence up to the moment when the spotter noticed the phrase. It should begin
/// 0.3 s early: speech detectors miss the weak first syllable of "computer". `recognise` turns
/// samples into text, or returns nothing if it cannot. It hears only the last 1.5 s, so the
/// answer also has only the words in them, and the first of those can be cut in half.
///
/// The spotter can notice one call twice, half a second apart, and both would be confirmed. So once
/// a call counts, `heard` must begin behind the sound that confirmed it: at the hit, or
/// [`AGAIN_AFTER`] later if that took the second question.
///
/// The spotter often notices a phrase before its last sound has ended. If the answer is
/// [`Dropped::NotSaid`], ask once more [`AGAIN_AFTER`] later, with what was heard since. `waited`
/// is the time since the spotter noticed the phrase. `recognise` is never interrupted; what comes
/// too late is dropped.
pub fn listen_again(
    phrase: Phrase,
    heard: &[i16],
    waited: Duration,
    recognise: impl FnOnce(&[i16]) -> Option<String>,
) -> Result<Around, Dropped> {
    let started = Instant::now();
    let ending = &heard[heard.len().saturating_sub(CLOSE)..];
    let text = recognise(ending).ok_or(Dropped::NoAnswer)?;
    if waited + started.elapsed() > LONGEST_WAIT {
        return Err(Dropped::TooLate);
    }
    // The spotter noticed what was said last.
    find_phrase(&text, phrase).pop().ok_or(Dropped::NotSaid)
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;

    fn ask(
        heard: &[i16],
        recognise: impl FnOnce(&[i16]) -> Option<String>,
    ) -> Result<Around, Dropped> {
        listen_again(Phrase::Computer, heard, Duration::ZERO, recognise)
    }

    #[test]
    fn the_words_must_be_there() {
        let hear = |text: &str| ask(&[], |_| Some(text.to_string()));
        assert_eq!(hear("Okay, computer.").unwrap().before, ["okay"]);
        assert_eq!(hear("I will compute her."), Err(Dropped::NotSaid));
        assert_eq!(hear(""), Err(Dropped::NotSaid));
        assert_eq!(ask(&[], |_| None), Err(Dropped::NoAnswer));
    }

    #[test]
    fn an_earlier_call_does_not_confirm_a_later_one() {
        // A call with a loud 1, and then something else with a loud 2.
        let mut heard = vec![1; CLOSE];
        heard.extend(vec![2; CLOSE]);
        let answer = ask(&heard, |samples| {
            let has_call = samples.contains(&1);
            Some(
                if has_call {
                    "Thank you, computer."
                } else {
                    "Make it bigger."
                }
                .to_string(),
            )
        });
        assert_eq!(answer, Err(Dropped::NotSaid));
    }

    #[test]
    fn the_last_of_two_calls_was_noticed() {
        let answer = ask(&[], |_| Some("Computer, stop. Computer, go".to_string()));
        assert_eq!(answer.unwrap().after, ["go"]);
    }

    #[test]
    fn a_late_answer_is_dropped() {
        let answer = ask(&[], |_| {
            thread::sleep(LONGEST_WAIT + Duration::from_millis(20));
            Some("computer".to_string())
        });
        assert_eq!(answer, Err(Dropped::TooLate));

        // The time before a second question counts too.
        let hear = |_: &[i16]| Some("computer".to_string());
        let asked_again = listen_again(Phrase::Computer, &[], LONGEST_WAIT, hear);
        assert_eq!(asked_again, Err(Dropped::TooLate));
    }
}
