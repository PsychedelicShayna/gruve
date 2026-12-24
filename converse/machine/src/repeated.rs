//! When somebody said a command, if they may have said it more than once. What was ordered since is not
//! meant by it.
//!
//! In doubt it is the earliest time that anybody heard, because then nothing is taken back or sent that
//! nobody meant. The last time counts only if nobody ever heard anything but the command.

use gruve_events::Command;

use crate::phrases::{find_first_words, find_sayings, fits_into, is_denial};
use crate::places::find_same_place;

/// One stretch of speech of the person, as it was heard.
pub(crate) struct Piece {
    /// None if nobody knows them.
    pub(crate) words: Option<Vec<String>>,
    /// Every answer that can be right about it, also the one with these words.
    pub(crate) answers: Vec<Vec<String>>,
}

/// An answer about the first pieces, so many of them.
pub(crate) struct Answer {
    pub(crate) pieces: usize,
    pub(crate) words: Vec<String>,
}

/// All that is known about it.
pub(crate) struct Evidence<'a> {
    pub(crate) command: Command,
    pub(crate) pieces: &'a [Piece],
    /// The final text is one of them, or it is made of the pieces.
    pub(crate) answers: &'a [Answer],
}

impl Evidence<'_> {
    /// The first piece in which the one that counts can have begun, if any answer about a piece has it.
    pub(crate) fn find_piece(&self) -> Option<usize> {
        let begun = self.pieces.iter().position(|it| self.has_begun(it))?;
        let last = self.pieces.iter().rposition(|it| self.is_whole(it));
        Some(match last {
            Some(last) if self.is_clear() => last,
            _ => self.find_earliest(begun),
        })
    }

    fn find_first_word(&self, words: &[String]) -> Option<usize> {
        let found = find_first_words(&words.join(" "), self.command);
        found.first().copied()
    }

    fn has_begun(&self, piece: &Piece) -> bool {
        let mut answers = piece.answers.iter();
        answers.any(|it| self.find_first_word(it).is_some())
    }

    /// Whether every answer about it has all of the command.
    fn is_whole(&self, piece: &Piece) -> bool {
        let mut answers = piece.answers.iter();
        let is_said = |words: &Vec<String>| !find_sayings(words, self.command).is_empty();
        !piece.answers.is_empty() && answers.all(is_said)
    }

    /// Whether every answer about anything has only the command and what can stand around it.
    fn is_clear(&self) -> bool {
        let of_pieces = self.pieces.iter().flat_map(|it| &it.answers);
        let mut heard = of_pieces.chain(self.answers.iter().map(|it| &it.words));
        self.pieces.iter().all(|it| it.words.is_some())
            && heard.all(|it| fits_into(&it.join(" "), self.command))
    }

    /// The first piece where any answer has it, or the very first one if a "don't" may stand before it.
    fn find_earliest(&self, begun: usize) -> usize {
        let of_all = self.answers.iter().filter_map(|it| self.find_place(it));
        let first = of_all.fold(begun, usize::min);
        let is_denied = |words: &Vec<String>| words.iter().any(|it| is_denial(it, self.command));
        let mut before = self.pieces[..=first].iter().flat_map(|it| &it.answers);
        if before.any(is_denied) { 0 } else { first }
    }

    /// The piece in which this answer has it for the first time.
    fn find_place(&self, answer: &Answer) -> Option<usize> {
        let at = self.find_first_word(&answer.words)?;
        let mut before = answer.words[..at].iter();
        if before.any(|it| is_denial(it, self.command)) {
            return Some(0);
        }
        let mut words = Vec::new();
        let mut places = Vec::new();
        for (piece, it) in self.pieces[..answer.pieces].iter().enumerate() {
            // It is empty if nobody knows what was said there.
            let heard = it.words.clone().unwrap_or(vec![String::new()]);
            places.extend(vec![piece; heard.len()]);
            words.extend(heard);
        }
        // If nothing was understood in these pieces, it was said in one of them.
        Some(find_same_place(&answer.words, at, &words).map_or(0, |it| places[it]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::phrases::list_words;

    /// Each piece with all answers about it, and the answers about the first pieces. If no piece has
    /// the command, it can have begun in the first.
    fn find(pieces: &[&[&str]], answers: &[(usize, &str)]) -> usize {
        let pieces = pieces.iter().map(|answers| Piece {
            words: answers.last().map(|it| list_words(it)),
            answers: answers.iter().map(|it| list_words(it)).collect(),
        });
        let answers = answers.iter().map(|(pieces, words)| Answer {
            pieces: *pieces,
            words: list_words(words),
        });
        let evidence = Evidence {
            command: Command::NeverMind,
            pieces: &pieces.collect::<Vec<_>>(),
            answers: &answers.collect::<Vec<_>>(),
        };
        evidence.find_piece().unwrap_or(0)
    }

    const FITTING: &[&str] = &[
        "never mind",
        "never mind thanks",
        "computer never mind",
        "never mind never mind",
    ];
    const OTHER: &[&str] = &[
        "don't never mind",
        "never mind don't",
        "not never mind",
        "never mind tanks",
        "never kind",
        "don't",
        "",
    ];

    #[test]
    fn it_is_the_last_one_if_nobody_heard_anything_else() {
        for first in FITTING {
            for second in FITTING {
                for text in FITTING {
                    let pieces: [&[&str]; 2] = [&[first], &[second, first]];
                    let answers = [(1, *first), (2, *text)];
                    assert_eq!(find(&pieces, &answers), 1, "{pieces:?} {answers:?}");
                }
            }
        }
    }

    #[test]
    fn one_other_word_in_any_answer_leaves_it_with_the_first_one() {
        for plain in FITTING {
            for other in OTHER {
                for seconds in [[*plain, other], [*other, plain], [*other, other]] {
                    let pieces: [&[&str]; 2] = [&[plain], &seconds];
                    assert_eq!(find(&pieces, &[(2, plain)]), 0, "{pieces:?}");
                    let pieces: [&[&str]; 3] = [&[plain], &seconds, &[plain]];
                    // Silence in between is no other word.
                    let last = if other.is_empty() { 2 } else { 0 };
                    assert_eq!(find(&pieces, &[(3, plain)]), last, "{pieces:?}");
                }
                if !other.is_empty() {
                    let answers = [(1, *plain), (2, *other), (2, *plain)];
                    let found = find(&[&[plain], &[plain]], &answers);
                    assert_eq!(found, 0, "{plain:?} {answers:?}");
                }
            }
        }
    }

    #[test]
    fn the_first_one_is_where_any_answer_has_it() {
        // Only one was said, and what is before it was misheard.
        assert_eq!(
            find(&[&["tanks"], &["never mind"]], &[(2, "never mind")]),
            1
        );
        let text = "thanks never mind";
        // It began in the first piece, or an answer about that alone has it.
        assert_eq!(find(&[&["never"], &["mind"]], &[(2, "never mind")]), 0);
        let answers = [(1, "never mind"), (2, text)];
        assert_eq!(find(&[&["tanks"], &["never mind"]], &answers), 0);
        assert_eq!(find(&[&[""], &["kind never mind"]], &answers), 0);
        // Nobody knows what a "don't" belongs to, whoever heard it.
        assert_eq!(
            find(&[&["don't"], &["never mind"]], &[(2, "never mind")]),
            0
        );
        let answers = [(2, "tanks don't never mind"), (2, text)];
        assert_eq!(find(&[&["tanks"], &["never mind"]], &answers), 0);
        assert_eq!(find(&[&["tanks"], &["don't never mind"]], &[]), 0);
        // Another word is in the second one.
        assert_eq!(find(&[&["never mind"], &["kind never mind"]], &[]), 0);
        // One of the two was said in the piece that nobody recognised.
        let twice = [(2, "never mind never mind")];
        assert_eq!(find(&[&[], &["never mind"]], &twice), 0);
        // Nobody recognised the piece in between.
        let pieces: [&[&str]; 3] = [&["never mind"], &[], &["never mind"]];
        assert_eq!(find(&pieces, &[(3, "never mind never mind")]), 0);
    }
}
