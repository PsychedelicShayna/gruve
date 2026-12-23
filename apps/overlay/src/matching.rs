//! Finds which letters of a text survive in a corrected version of it, so that only the
//! others have to change on screen.

use std::ops::Range;

/// A word without case and punctuation, and where it stands.
struct Word {
    plain: String,
    letters: Range<usize>,
}

fn plain(letter: char) -> char {
    letter.to_lowercase().next().unwrap_or(letter)
}

fn find_words(text: &[char]) -> Vec<Word> {
    let mut words = Vec::new();
    let mut begin = 0;

    for piece in text.split_inclusive(|letter| *letter == ' ') {
        let letters = begin..begin + piece.len();
        let plain = piece
            .iter()
            .filter(|letter| letter.is_alphanumeric())
            .map(|letter| plain(*letter))
            .collect();

        words.push(Word { plain, letters });
        begin += piece.len();
    }

    words
}

/// The longest series of words that both texts have in the same order, as pairs of indexes.
fn find_common_words(old: &[Word], new: &[Word]) -> Vec<(usize, usize)> {
    let width = new.len() + 1;
    let mut longest = vec![0u32; (old.len() + 1) * width];

    for old_index in (0..old.len()).rev() {
        for new_index in (0..new.len()).rev() {
            let here = old_index * width + new_index;
            longest[here] = if old[old_index].plain == new[new_index].plain {
                longest[here + width + 1] + 1
            } else {
                longest[here + width].max(longest[here + 1])
            };
        }
    }

    let mut pairs = Vec::new();
    let (mut old_index, mut new_index) = (0, 0);

    while old_index < old.len() && new_index < new.len() {
        let here = old_index * width + new_index;

        if old[old_index].plain == new[new_index].plain {
            pairs.push((old_index, new_index));
            old_index += 1;
            new_index += 1;
        } else if longest[here + width] >= longest[here + 1] {
            old_index += 1;
        } else {
            new_index += 1;
        }
    }

    pairs
}

/// For every letter of `new`, the letter of `old` that can stay for it.
pub fn find_surviving_letters(old: &[char], new: &[char]) -> Vec<Option<usize>> {
    let old_words = find_words(old);
    let new_words = find_words(new);
    let mut survivors = vec![None; new.len()];

    for (old_word, new_word) in find_common_words(&old_words, &new_words) {
        let mut candidates = old_words[old_word].letters.clone().peekable();

        for index in new_words[new_word].letters.clone() {
            // Punctuation that is gone, or that is new, must not hold up the letters.
            while let Some(candidate) = candidates.peek().copied() {
                let is_dropped_mark = !old[candidate].is_alphanumeric()
                    && old[candidate] != new[index]
                    && (new[index].is_alphanumeric() || new[index] == ' ');
                if !is_dropped_mark {
                    break;
                }
                candidates.next();
            }

            let Some(candidate) = candidates.peek().copied() else {
                break;
            };
            if old[candidate] == new[index] {
                survivors[index] = Some(candidate);
            }
            if plain(old[candidate]) == plain(new[index]) {
                candidates.next();
            }
        }
    }

    survivors
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The new text with a dot for every letter that has to change.
    fn unchanged(old: &str, new: &str) -> String {
        let old: Vec<char> = old.chars().collect();
        let new: Vec<char> = new.chars().collect();

        find_surviving_letters(&old, &new)
            .iter()
            .zip(&new)
            .map(|(survivor, letter)| if survivor.is_some() { *letter } else { '_' })
            .collect()
    }

    #[test]
    fn a_full_stop_and_a_capital_leave_the_words_alone() {
        assert_eq!(
            unchanged("Water the. Plants today", "Water the plants today"),
            "Water the _lants today"
        );
    }

    #[test]
    fn a_new_comma_leaves_the_words_alone() {
        assert_eq!(
            unchanged("yes water them", "yes, water them"),
            "yes_ water them"
        );
    }

    #[test]
    fn only_a_wrong_word_changes() {
        assert_eq!(
            unchanged("turn the lamb on", "turn the lamp on"),
            "turn the _____on"
        );
    }

    #[test]
    fn a_longer_text_keeps_its_beginning() {
        assert_eq!(
            unchanged("water the", "water the plants"),
            "water the_______"
        );
    }
}
