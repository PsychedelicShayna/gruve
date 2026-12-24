//! The second of the local checks: the recogniser that also writes the text listens to the
//! sentence again. The phrase must be among its words.

use std::time::{Duration, Instant};

use gruve_events::Phrase;

use crate::{
    SAMPLE_RATE,
    words::{Around, find_phrase, split_into_words},
};

/// After the spotter noticed the phrase. A later answer would make GRUVE listen when nobody expects
/// it any more.
const LONGEST_WAIT: Duration = Duration::from_millis(1500);

/// How much more of the sound a second question should contain.
pub const AGAIN_AFTER: Duration = Duration::from_millis(300);

/// Long enough for both phrases, spoken slowly.
const CLOSE: usize = SAMPLE_RATE as usize * 3 / 2;

/// The spotter notices a phrase so soon that rarely more words follow it. With more, it can be an
/// earlier call that the text has, and not the one that was noticed.
const MOST_WORDS_AFTER: usize = 3;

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
/// [`Dropped::NotSaid`], ask once more [`AGAIN_AFTER`] later, with what was heard since. `waited`
/// is the time since the spotter noticed the phrase. `recognise` is never interrupted; what comes
/// too late is dropped.
pub fn listen_again(
    phrase: Phrase,
    heard: &[i16],
    waited: Duration,
    mut recognise: impl FnMut(&[i16]) -> Option<String>,
) -> Result<Around, Dropped> {
    let started = Instant::now();
    let sentence = recognise(heard).ok_or(Dropped::NoAnswer)?;
    // The spotter noticed what was said last.
    let mut around = find_phrase(&sentence, phrase)
        .pop()
        .filter(|around| around.after.len() <= MOST_WORDS_AFTER);

    // Recognisers tend to stop at the end of a sentence, and then leave out a name after it.
    if around.is_none() && heard.len() > CLOSE {
        let ending = recognise(&heard[heard.len() - CLOSE..]).ok_or(Dropped::NoAnswer)?;
        around = find_phrase(&ending, phrase).pop().map(|found| {
            let mut before = split_into_words(&sentence);
            if before.ends_with(&found.after) {
                before.truncate(before.len() - found.after.len());
            }
            Around { before, ..found }
        });
    }

    if waited + started.elapsed() > LONGEST_WAIT {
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

    fn ask(
        heard: &[i16],
        recognise: impl FnMut(&[i16]) -> Option<String>,
    ) -> Result<Around, Dropped> {
        listen_again(Phrase::Computer, heard, Duration::ZERO, recognise)
    }

    /// The recogniser hears this in the whole sentence, and that in its last 1.5 s.
    fn hear(sentence: &str, ending: &str) -> Result<Around, Dropped> {
        ask(&vec![0; 3 * CLOSE], |samples| {
            let text = if samples.len() == CLOSE {
                ending
            } else {
                sentence
            };
            Some(text.to_string())
        })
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
    fn a_name_after_the_end_of_a_sentence_is_heard_too() {
        let around = hear("That is enough.", "computer").unwrap();
        assert_eq!(around.before, ["that", "is", "enough"]);

        // The text of the sentence can also have only what follows the name.
        let around = hear("Turn off.", "Computer, turn off").unwrap();
        assert!(around.before.is_empty());
        assert_eq!(around.after, ["turn", "off"]);
    }

    #[test]
    fn an_earlier_call_does_not_confirm_a_later_one() {
        let earlier = "Computer, read me the last line.";
        assert_eq!(hear(earlier, "again, compute"), Err(Dropped::NotSaid));
        assert!(hear(earlier, "try again, computer").is_ok());
        // This much can follow before the spotter notices it.
        assert!(hear("Computer, read me the", "").is_ok());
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

    #[test]
    fn the_whole_segment_keeps_the_phrase_that_was_noticed() {
        let noticed = |text: &str| ask(&[], |_| Some(text.to_string())).unwrap();
        let whole = "Computer, open the shop. No, computer, the other one.";

        let first = complete(Phrase::Computer, &noticed("computer"), whole).unwrap();
        assert!(first.before.is_empty());
        let second = noticed("Computer, open the shop. No, computer");
        let second = complete(Phrase::Computer, &second, whole).unwrap();
        assert_eq!(second.after, ["the", "other", "one"]);
        assert_eq!(complete(Phrase::Computer, &second, "never mind"), None);
    }
}
