//! When somebody said a command for the last time, if they may have said it more than once. What was
//! ordered since is not meant by it.
//!
//! In doubt it is an earlier time, because then nothing is taken back or sent that nobody meant.

use gruve_events::Command;

use crate::phrases::{count_beginnings, find_sayings, fits_into, has_word_of, is_denial};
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
    pub(crate) answers: &'a [Answer],
    /// The final text of everything.
    pub(crate) text: &'a [String],
}

/// A word of a piece. It is empty if nobody knows what was said there.
struct Placed {
    word: String,
    piece: usize,
}

/// Where the words begin that can speak against a command.
#[derive(Clone, Copy)]
struct Begin {
    at: usize,
    piece: usize,
}

impl Evidence<'_> {
    /// The first piece in which the last one can have begun, if any answer about a piece has it.
    pub(crate) fn find_piece(&self) -> Option<usize> {
        let row = self.list_row();
        let words: Vec<_> = row.iter().map(|it| it.word.clone()).collect();
        let sayings = find_sayings(&words, self.command);
        let settled = self.count_settled(&row);
        let in_text = self.find_piece_in_text(&row);

        let mut pieces = 0..self.pieces.len();
        let last = pieces.rfind(|it| {
            let before = sayings.iter().rfind(|at| row[**at].piece < *it).copied();
            let begin = self.find_begin(&row, before, *it, settled);
            let next = sayings.iter().find(|at| row[**at].piece > *it);
            let has_it = sayings.iter().any(|at| row[*at].piece == *it);
            let is_alone =
                has_it && self.do_fit(&words[begin.at..next.map_or(row.len(), |at| *at)]);
            // The newest answer about a piece can have missed it.
            let is_there = in_text == Some(*it) || (settled > 0 && *it >= settled);
            let can_be = is_alone || (is_there && self.count_in_piece(*it) > 0);
            can_be && !self.is_denied(&row, begin, *it)
        });
        if last.is_some() {
            return last;
        }

        let mut pieces = 0..self.pieces.len();
        let begun = pieces.find(|it| self.count_in_piece(*it) > 0)?;
        let first = in_text.map_or(begun, |it| it.min(begun));
        Some(if self.has_denial(first + 1) { 0 } else { first })
    }

    /// The words of all pieces.
    fn list_row(&self) -> Vec<Placed> {
        let mut row = Vec::new();
        for (piece, it) in self.pieces.iter().enumerate() {
            let words = it.words.clone().unwrap_or(vec![String::new()]);
            row.extend(words.into_iter().map(|word| Placed { word, piece }));
        }
        row
    }

    fn do_fit(&self, words: &[String]) -> bool {
        let mut known = words.iter();
        known.all(|it| !it.is_empty() && fits_into(it, self.command))
    }

    /// From where on words can speak against a command in this piece: from the one before it, and
    /// behind what is settled.
    fn find_begin(
        &self,
        row: &[Placed],
        before: Option<usize>,
        piece: usize,
        settled: usize,
    ) -> Begin {
        let settled = if piece >= settled { settled } else { 0 };
        let count = row.iter().take_while(|it| it.piece < settled).count();
        Begin {
            at: before.unwrap_or(0).max(count),
            piece: before.map_or(0, |it| row[it].piece).max(settled),
        }
    }

    /// Whether these words, which begin at this place, can stand for others that the text has before its
    /// last command. "Tanks" can be the "thanks" there. But if the text has fewer words, it lacks one
    /// of these, and that can be a "don't".
    fn has_room(&self, at: usize, words: &[String]) -> bool {
        let last = find_sayings(self.text, self.command).pop();
        let is_there = at + words.len() <= last.unwrap_or(0);
        let is_denied = words.iter().any(|it| is_denial(it, self.command));
        self.do_fit(words) || (is_there && !is_denied)
    }

    /// Whether any answer has a word between the command before and the one in this piece that speaks
    /// against it. All answers count, because nobody knows which one is right.
    fn is_denied(&self, row: &[Placed], begin: Begin, piece: usize) -> bool {
        let mut pieces = begin.piece..=piece;
        pieces.any(|nth| {
            let at = row.iter().take_while(|it| it.piece < nth).count();
            let unknown = [String::new()];
            let is_unknown = nth < piece && self.pieces[nth].words.is_none();
            let mut answers = self.pieces[nth].answers.iter();
            is_unknown && !self.has_room(at, &unknown)
                || answers.any(|words| {
                    let is_other = |it: &&String| !has_word_of(it, self.command);
                    let lead = words.iter().take_while(is_other).count();
                    let last = find_sayings(words, self.command).pop();
                    match nth == piece {
                        true => !self.has_room(at, &words[..lead]),
                        // What is behind the command before.
                        false => !self.has_room(at.max(begin.at), &words[last.unwrap_or(0)..]),
                    }
                })
        })
    }

    /// Whether any answer about the first pieces has a word that turns round what follows.
    fn has_denial(&self, pieces: usize) -> bool {
        let answers = self.pieces[..pieces].iter().flat_map(|it| &it.answers);
        let mut words = answers.flatten();
        words.any(|it| is_denial(it, self.command))
    }

    /// How often the command can have begun in this piece, by the answer that has it most often.
    fn count_in_piece(&self, piece: usize) -> usize {
        let answers = self.pieces[piece].answers.iter();
        let counts = answers.map(|it| count_beginnings(&it.join(" "), self.command));
        counts.max().unwrap_or(0)
    }

    /// How often it can have begun in the first pieces, for each number of them. An answer can have it
    /// more often than its pieces, and those behind them add theirs.
    fn count_up_to_each(&self) -> Vec<usize> {
        let mut counts: Vec<usize> = Vec::new();
        for pieces in 0..=self.pieces.len() {
            let in_pieces = match pieces.checked_sub(1) {
                Some(last) => counts[last] + self.count_in_piece(last),
                None => 0,
            };
            let answers = self.answers.iter().filter(|it| it.pieces == pieces);
            let in_answers = answers.map(|it| count_beginnings(&it.words.join(" "), self.command));
            counts.push(in_answers.max().unwrap_or(0).max(in_pieces));
        }
        counts
    }

    /// How many pieces surely came before the last command. An answer about them had only commands and
    /// what stands around them, and nobody heard as many there as the final text has. So whatever
    /// other word a piece of them has for a "thank you" does not matter, unless it can be a "don't".
    fn count_settled(&self, row: &[Placed]) -> usize {
        let wanted = find_sayings(self.text, self.command).len();
        let counts = self.count_up_to_each();
        let settles = |it: &&Answer| {
            let last = find_sayings(&it.words, self.command).pop();
            let behind = &it.words[last.unwrap_or(0)..];
            let heard = row.iter().filter(|word| word.piece < it.pieces).count();
            self.do_fit(behind)
                && counts[it.pieces] < wanted
                && it.words.len() >= heard
                && !self.has_denial(it.pieces)
        };
        let answers = self.answers.iter().filter(settles);
        answers.map(|it| it.pieces).max().unwrap_or(0)
    }

    /// The piece where the last whole command of the final text began. If an earlier answer has as
    /// many of them, nothing that was said later can be the last one. Of several answers about the
    /// same pieces, the one with the earliest place counts, because nobody knows which is right.
    fn find_piece_in_text(&self, row: &[Placed]) -> Option<usize> {
        let count = |words: &[String]| find_sayings(words, self.command).len();
        let wanted = count(self.text);
        if wanted == 0 {
            return None;
        }
        let texts = self.answers.iter().map(|it| (it.pieces, &it.words[..]));
        let texts = texts.chain([(self.pieces.len(), self.text)]);
        let texts: Vec<_> = texts.filter(|(_, words)| count(words) >= wanted).collect();

        let pieces = texts.iter().map(|(pieces, _)| *pieces).min()?;
        let heard = row.iter().filter(|it| it.piece < pieces);
        let (words, places): (Vec<_>, Vec<_>) = heard.map(|it| (it.word.clone(), it.piece)).unzip();
        let shortest = texts.iter().filter(|(it, _)| *it == pieces);
        let found = shortest.filter_map(|(_, text)| {
            let last = find_sayings(text, self.command).pop()?;
            find_same_place(text, last, &words).map(|at| places[at])
        });
        // If nothing was understood in these pieces, it was said in one of them.
        found.min().or((pieces > 0).then_some(0))
    }
}

#[cfg(test)]
mod tests {
    use std::slice;

    use super::*;
    use crate::phrases::list_words;

    const COMMAND: Command = Command::NeverMind;

    /// If no piece has it, it can have begun in the first.
    fn find(pieces: &[&[&str]], answers: &[(usize, &str)], text: &str) -> usize {
        let pieces = pieces.iter().map(|answers| Piece {
            words: answers.last().map(|it| list_words(it)),
            answers: answers.iter().map(|it| list_words(it)).collect(),
        });
        let answers = answers.iter().map(|(pieces, words)| Answer {
            pieces: *pieces,
            words: list_words(words),
        });
        let evidence = Evidence {
            command: COMMAND,
            pieces: &pieces.collect::<Vec<_>>(),
            answers: &answers.collect::<Vec<_>>(),
            text: &list_words(text),
        };
        evidence.find_piece().unwrap_or(0)
    }

    const FIRST: &[&str] = &[
        "never mind",
        "never mind thanks",
        "never mind tanks",
        "never kind",
        "never mind never mind",
        "never",
    ];
    const TEXTS: &[&str] = &[
        "",
        "thanks",
        "never mind",
        "never mind thank you",
        "never mind never mind",
        "never mind thanks never mind",
        "never mind never mind thank you",
    ];

    /// Whatever else was heard.
    fn for_all(mut check: impl FnMut(&[&str], &[(usize, &str)], &str)) {
        for (at, one) in FIRST.iter().enumerate() {
            for other in &FIRST[at..] {
                for first in TEXTS {
                    for both in TEXTS {
                        for text in &TEXTS[2..] {
                            check(&[one, other], &[(1, first), (2, both)], text);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_dont_in_any_answer_leaves_it_with_the_earlier_one() {
        let plain = ["never mind", "never mind thanks", "computer never mind", ""];
        let denied = ["don't never mind", "don't ever mind", "do not never mind"];
        for_all(|first, answers, text| {
            for denied in denied {
                for plain in plain {
                    for second in [[denied, plain], [plain, denied]] {
                        let found = find(&[first, &second], answers, text);
                        assert_eq!(found, 0, "{first:?} {second:?} {answers:?} {text:?}");
                    }
                    for second in [["don't", "thanks"], ["thanks", "don't"], ["don't", ""]] {
                        let pieces = [first, &second, &[plain, "never mind"]];
                        let found = find(&pieces, answers, text);
                        assert_eq!(found, 0, "{pieces:?} {answers:?} {text:?}");
                    }
                }
            }
        });
    }

    #[test]
    fn it_is_the_last_one_that_the_text_can_have() {
        let is_last = |pieces: &[&str], answers: &[(usize, &str)], text: &str, last: usize| {
            let pieces: Vec<_> = pieces.iter().map(slice::from_ref).collect();
            let found = find(&pieces, answers, text);
            assert_eq!(found, last, "{pieces:?} {answers:?} {text:?}");
        };
        // The text has no room for the other word.
        is_last(
            &["never mind", "down never mind"],
            &[],
            "never mind never mind",
            0,
        );
        is_last(
            &["never mind", "tanks never mind"],
            &[],
            "never mind thanks never mind",
            1,
        );
        // What is before the other command does not matter.
        is_last(
            &["tanks a lot", "never mind", "never mind"],
            &[],
            "never mind never mind",
            2,
        );
        let answers = [(1, "never mind thanks never mind")];
        let thrice = "never mind never mind never mind";
        is_last(
            &["never mind kind never mind", "never mind"],
            &answers,
            thrice,
            1,
        );
        // What is settled does not matter for a command within it.
        let answers = [(2, "computer never mind never mind thanks")];
        let first = "computer never mind";
        is_last(
            &[first, "never mind tanks", "kind never mind"],
            &answers,
            thrice,
            0,
        );
        // Another word behind a later command is no matter of this one.
        let once = "never mind thank you";
        let three = ["never mind", "never mind", "never mind kind"];
        is_last(&three, &[(1, once)], once, 1);
        // An earlier answer without the second one says nothing.
        let text = "computer never mind thanks never mind";
        is_last(
            &["computer never mind", "tanks never mind"],
            &[(1, "never mind")],
            text,
            1,
        );
        // Nobody knows what was said in between, unless the text does.
        let gap: [&[&str]; 3] = [&["never mind"], &[], &["never mind"]];
        assert_eq!(find(&gap, &[], "never mind never mind"), 0);
        assert_eq!(find(&gap, &[], "never mind thanks never mind"), 2);
        // The answer lacks a word that was heard.
        is_last(
            &["never mind kind", "never mind"],
            &[(1, "never mind")],
            "never mind never mind",
            0,
        );

        // Both were already heard before the last piece: in one, or in an answer and the next.
        let thanks = "never mind never mind thank you";
        let one = "never mind thank you thank you";
        is_last(
            &["never mind never mind kind", "never mind"],
            &[(1, one)],
            thanks,
            0,
        );
        let answers = [(1, "never mind"), (3, one)];
        is_last(
            &["never kind", "never mind", "kind", "never mind"],
            &answers,
            thanks,
            1,
        );

        // An answer about the first piece alone has it, or one of two about both has it there.
        let first = [(1, "never mind")];
        is_last(&["never kind", "kind never mind"], &first, "never mind", 0);
        is_last(&["", "kind never mind"], &first, "never mind", 0);
        let both = [(2, "never mind thank you thanks")];
        is_last(
            &["never kind", "kind never mind"],
            &both,
            "thanks thanks thanks never mind",
            0,
        );
    }

    #[test]
    fn a_command_with_nothing_else_around_it_is_the_last_one() {
        for_all(|_, answers, text| {
            let pieces: [&[&str]; 2] = [&["never mind thanks"], &["never mind"]];
            assert_eq!(find(&pieces, answers, text), 1, "{answers:?} {text:?}");
        });
    }
}
