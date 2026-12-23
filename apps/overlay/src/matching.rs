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

/// The longest series of things that are the same on both sides and in the same order, as pairs
/// of indexes.
fn find_common<T>(old: &[T], new: &[T], is_same: impl Fn(&T, &T) -> bool) -> Vec<(usize, usize)> {
    let width = new.len() + 1;
    let mut longest = vec![0u32; (old.len() + 1) * width];

    for old_index in (0..old.len()).rev() {
        for new_index in (0..new.len()).rev() {
            let here = old_index * width + new_index;
            longest[here] = if is_same(&old[old_index], &new[new_index]) {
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

        if is_same(&old[old_index], &new[new_index]) {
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

/// Whether one word was probably misheard as the other. Then they share most of their letters,
/// or all but one, as "it" and "is" do.
fn is_similar(old: &Word, new: &Word) -> bool {
    let old: Vec<char> = old.plain.chars().collect();
    let new: Vec<char> = new.plain.chars().collect();
    let common = find_common(&old, &new, |old, new| old == new).len();

    let longer = old.len().max(new.len());
    common > 0 && (2 * common > longer || common + 1 == longer)
}

/// The words that belong together: first those that are equal, then similar ones between them.
fn find_common_words(old: &[Word], new: &[Word]) -> Vec<(usize, usize)> {
    let equal = find_common(old, new, |old, new| old.plain == new.plain);
    let mut pairs = Vec::new();
    let (mut old_begin, mut new_begin) = (0, 0);

    for (old_end, new_end) in equal.into_iter().chain([(old.len(), new.len())]) {
        let old_between = &old[old_begin..old_end];
        let new_between = &new[new_begin..new_end];
        let similar = find_common(old_between, new_between, is_similar);
        let similar = similar
            .into_iter()
            .map(|(old, new)| (old_begin + old, new_begin + new));

        pairs.extend(similar);
        pairs.push((old_end, new_end));
        (old_begin, new_begin) = (old_end + 1, new_end + 1);
    }

    // The last pair is only the end of both texts.
    pairs.pop();
    pairs
}

/// For every letter of `new`, the letter of `old` that can stay for it.
pub fn find_surviving_letters(old: &[char], new: &[char]) -> Vec<Option<usize>> {
    let old_words = find_words(old);
    let new_words = find_words(new);
    let mut survivors = vec![None; new.len()];

    for (old_word, new_word) in find_common_words(&old_words, &new_words) {
        let old_letters = old_words[old_word].letters.clone();
        let new_letters = new_words[new_word].letters.clone();
        let (old_begin, new_begin) = (old_letters.start, new_letters.start);

        let common = find_common(&old[old_letters], &new[new_letters], |old, new| old == new);
        for (old_letter, new_letter) in common {
            survivors[new_begin + new_letter] = Some(old_begin + old_letter);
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
    fn only_the_wrong_letter_of_a_word_changes() {
        assert_eq!(
            unchanged("turn the lamb on", "turn the lamp on"),
            "turn the lam_ on"
        );
    }

    #[test]
    fn the_right_letter_of_a_short_word_stays() {
        assert_eq!(unchanged("it was on", "is was in"), "i_ was _n");
    }

    #[test]
    fn a_different_word_does_not_keep_single_letters() {
        assert_eq!(
            unchanged("turn the radio on", "turn the lamp on"),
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
