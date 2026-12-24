//! Finds a wake phrase among the words of a recogniser. Only whole words count. Punctuation and
//! capitals do not, because a recogniser guesses them.

use std::fmt;

use gruve_events::Phrase;

/// The words around a wake phrase, in lower case and without punctuation.
#[derive(Clone, PartialEq, Eq)]
pub struct Around {
    pub before: Vec<String>,
    pub after: Vec<String>,
}

/// Only how many words there are. What somebody said must not end up in a log.
impl fmt::Debug for Around {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (before, after) = (self.before.len(), self.after.len());
        write!(out, "Around {{ {before} words before, {after} after }}")
    }
}

/// The ways in which recognisers write a phrase.
fn list_spellings(phrase: Phrase) -> &'static [&'static [&'static str]] {
    match phrase {
        Phrase::Computer => &[&["computer"]],
        Phrase::NumberOne => &[
            &["number", "one"],
            &["number", "1"],
            &["no", "1"],
            &["#", "1"],
            // What they make of the phrase when nothing follows it.
            &["number", "ones"],
        ],
    }
}

pub(crate) fn split_into_words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .replace('’', "'")
        .replace('#', " # ")
        .split(|sign: char| !sign.is_alphanumeric() && !matches!(sign, '\'' | '#'))
        .filter(|word| !word.is_empty())
        .map(String::from)
        .collect()
}

/// Every place where the phrase was said, in order.
pub(crate) fn find_phrase(text: &str, phrase: Phrase) -> Vec<Around> {
    let words = split_into_words(text);
    let find_length_at = |begin: usize| {
        list_spellings(phrase)
            .iter()
            .find(|spelling| {
                words[begin..].len() >= spelling.len()
                    && spelling.iter().zip(&words[begin..]).all(|(a, b)| a == b)
            })
            .map(|spelling| spelling.len())
    };

    (0..words.len())
        .filter_map(|begin| {
            let end = begin + find_length_at(begin)?;
            Some(Around {
                before: words[..begin].to_vec(),
                after: words[end..].to_vec(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(text: &str, phrase: Phrase) -> usize {
        find_phrase(text, phrase).len()
    }

    #[test]
    fn a_phrase_is_found_however_it_is_written() {
        for text in [
            "Number one.",
            "NUMBER ONE",
            "number 1",
            "No. 1, please",
            "#1!",
            "Number-one",
            "Number ones.",
        ] {
            assert_eq!(count(text, Phrase::NumberOne), 1, "{text}");
        }
        assert_eq!(count("Hey, Computer?", Phrase::Computer), 1);
    }

    #[test]
    fn only_whole_words_count() {
        for text in ["computers", "the computer's fan", "minicomputer", ""] {
            assert_eq!(count(text, Phrase::Computer), 0, "{text}");
        }
        for text in [
            "number one's",
            "number ten",
            "one number",
            "phone number 12",
        ] {
            assert_eq!(count(text, Phrase::NumberOne), 0, "{text}");
        }
    }

    #[test]
    fn the_words_around_it_are_plain() {
        let found = find_phrase("Right, Number One: don’t stop!", Phrase::NumberOne);
        let expected = Around {
            before: vec!["right".into()],
            after: vec!["don't".into(), "stop".into()],
        };
        assert_eq!(found, [expected]);
        // Whoever logs it does not log what somebody said.
        assert_eq!(format!("{found:?}"), "[Around { 1 words before, 2 after }]");
    }
}
