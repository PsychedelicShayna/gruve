//! The second of the local checks: the recogniser that also writes the text listens to the
//! sentence again. The phrase must be among its words.

use std::time::{Duration, Instant};

use gruve_events::Phrase;

use crate::{
    SAMPLE_RATE,
    words::{Around, find_phrase, split_into_words},
};

/// An answer that comes later would make GRUVE listen when nobody expects it any more.
const LONGEST_WAIT: Duration = Duration::from_millis(1500);

/// How much more of the sound a second question should contain.
pub const AGAIN_AFTER: Duration = Duration::from_millis(300);

/// Long enough for both phrases, spoken slowly.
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
/// samples into text, or returns nothing if it cannot.
///
/// The spotter often notices a phrase before its last sound has ended. If the answer is
/// [`Dropped::NotSaid`], ask once more [`AGAIN_AFTER`] later, with what was heard since.
pub fn listen_again(
    phrase: Phrase,
    heard: &[i16],
    mut recognise: impl FnMut(&[i16]) -> Option<String>,
) -> Result<Around, Dropped> {
    let started = Instant::now();
    let sentence = recognise(heard).ok_or(Dropped::NoAnswer)?;
    // The spotter noticed what was said last.
    let mut around = find_phrase(&sentence, phrase).pop();

    // Recognisers tend to stop at the end of a sentence, and then leave out a name after it.
    if around.is_none() && heard.len() > CLOSE {
        let ending = recognise(&heard[heard.len() - CLOSE..]).ok_or(Dropped::NoAnswer)?;
        around = find_phrase(&ending, phrase).pop().map(|_| Around {
            before: split_into_words(&sentence),
            after: Vec::new(),
        });
    }

    if started.elapsed() > LONGEST_WAIT {
        return Err(Dropped::TooLate);
    }
    around.ok_or(Dropped::NotSaid)
}

/// Finds the same phrase again in the text of the whole segment, once it has ended. Then all the
/// words after it are known.
pub fn complete(phrase: Phrase, noticed: &Around, whole_text: &str) -> Option<Around> {
    find_phrase(whole_text, phrase)
        .into_iter()
        .min_by_key(|around| around.before.len().abs_diff(noticed.before.len()))
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;

    #[test]
    fn the_words_must_be_there() {
        let hear = |text: &str| listen_again(Phrase::Computer, &[], |_| Some(text.to_string()));
        assert_eq!(hear("Okay, computer.").unwrap().before, ["okay"]);
        assert_eq!(hear("I will compute her."), Err(Dropped::NotSaid));
        assert_eq!(hear(""), Err(Dropped::NotSaid));
        assert_eq!(
            listen_again(Phrase::Computer, &[], |_| None),
            Err(Dropped::NoAnswer)
        );
    }

    #[test]
    fn a_name_after_the_end_of_a_sentence_is_heard_too() {
        let heard = vec![0; 3 * CLOSE];
        let around = listen_again(Phrase::Computer, &heard, |samples| {
            let is_ending = samples.len() == CLOSE;
            Some(
                if is_ending {
                    "computer"
                } else {
                    "That is enough."
                }
                .to_string(),
            )
        });
        assert_eq!(around.unwrap().before, ["that", "is", "enough"]);
    }

    #[test]
    fn a_late_answer_is_dropped() {
        let answer = listen_again(Phrase::Computer, &[], |_| {
            thread::sleep(LONGEST_WAIT + Duration::from_millis(20));
            Some("computer".to_string())
        });
        assert_eq!(answer, Err(Dropped::TooLate));
    }

    #[test]
    fn the_whole_segment_keeps_the_phrase_that_was_noticed() {
        let noticed =
            |text: &str| listen_again(Phrase::Computer, &[], |_| Some(text.to_string())).unwrap();
        let whole = "Computer, open the shop. No, computer, the other one.";

        let first = complete(Phrase::Computer, &noticed("computer"), whole).unwrap();
        assert!(first.before.is_empty());
        let second = noticed("Computer, open the shop. No, computer");
        let second = complete(Phrase::Computer, &second, whole).unwrap();
        assert_eq!(second.after, ["the", "other", "one"]);
        assert_eq!(complete(Phrase::Computer, &second, "never mind"), None);
    }
}
