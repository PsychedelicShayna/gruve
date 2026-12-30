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
        // Profile phrases are known only to the local transcript router.
        Phrase::Configured => &[],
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
    let text = text.to_lowercase().replace('’', "'").replace('#', " # ");
    let mut words = vec![String::new()];
    let mut signs = text.chars().peekable();
    while let Some(sign) = signs.next() {
        let word = words.last_mut().expect("there is always a word");
        let is_before_digit = signs.peek().is_some_and(|it| it.is_numeric());
        // "1.5" and "1,000" are one number, and so are "-1" and ".5". In "number-1" it is a hyphen,
        // but no other sign is one.
        let is_in_number = is_before_digit
            && match sign {
                '.' | ',' if word.ends_with(char::is_numeric) => true,
                '.' | '-' => !word.ends_with(char::is_alphanumeric),
                '+' | '−' => true,
                _ => false,
            };
        // An apostrophe inside a word belongs to it.
        if sign.is_alphanumeric() || matches!(sign, '\'' | '#') || is_in_number {
            word.push(sign);
        } else {
            words.push(String::new());
        }
    }
    let words = words.iter().map(|word| word.trim_matches('\''));
    let words = words.filter(|word| !word.is_empty());
    words.map(String::from).collect()
}

/// Writes "number one" always in the same way, so that two texts can be compared.
pub(crate) fn unify_spelling(words: &[String]) -> Vec<String> {
    let mut unified = Vec::new();
    let mut left = words;
    while let Some((word, others)) = left.split_first() {
        let is_next = |spelling: &&&[&str]| {
            left.len() >= spelling.len() && spelling.iter().zip(left).all(|(a, b)| a == b)
        };
        let spellings = list_spellings(Phrase::NumberOne);
        left = match spellings.iter().find(is_next) {
            Some(spelling) => {
                unified.extend(["number", "one"].map(String::from));
                &left[spelling.len()..]
            }
            None => {
                unified.push(word.clone());
                others
            }
        };
    }
    unified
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

    /// The reports of the benchmark count by the same rules, and test them with the same file.
    #[test]
    fn only_whole_words_count_however_they_are_written() {
        let rows = include_str!("../phrases.tsv").lines();
        for row in rows.filter(|row| !row.starts_with('#')) {
            let [phrase, times, text] = row.split('\t').collect::<Vec<_>>()[..] else {
                panic!("not three columns: {row}");
            };
            let phrase = match phrase {
                "computer" => Phrase::Computer,
                "number one" => Phrase::NumberOne,
                other => panic!("no such phrase: {other}"),
            };
            assert_eq!(
                count(text, phrase),
                times.parse::<usize>().unwrap(),
                "{text}"
            );
        }
        assert_eq!(count("", Phrase::Computer), 0);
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
