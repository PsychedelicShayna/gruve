//! Compares two texts about the same words, word by word.

/// How many words would have to be changed to turn one text into the first words of the other: into
/// none of them, into the first one, and so on, up to all of them.
pub(crate) fn count_changes<'a>(
    one: impl Iterator<Item = &'a String>,
    other: impl Iterator<Item = &'a String>,
) -> Vec<usize> {
    let other: Vec<_> = other.collect();
    let mut costs: Vec<usize> = (0..=other.len()).collect();
    for (row, word) in one.enumerate() {
        let mut diagonal = costs[0];
        costs[0] = row + 1;
        for (column, candidate) in other.iter().enumerate() {
            let replaced = diagonal + usize::from(word != *candidate);
            diagonal = costs[column + 1];
            costs[column + 1] = replaced.min(diagonal + 1).min(costs[column] + 1);
        }
    }
    costs
}

/// Which word of the other text stands for this one, if as few words as possible were heard in
/// another way. If more than one can, it is the first of them.
pub(crate) fn find_same_place(words: &[String], at: usize, other: &[String]) -> Option<usize> {
    let before = count_changes(words[..at].iter(), other.iter());
    let behind = count_changes(words[at + 1..].iter().rev(), other.iter().rev());
    let count = |place: &usize| {
        let changed = usize::from(words[at] != other[*place]);
        before[*place] + changed + behind[other.len() - place - 1]
    };
    // Of equal ones this gives the first.
    (0..other.len()).min_by_key(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn a_word_is_found_where_most_words_around_it_are_the_same() {
        let find = |text: &str, at, other: &str| find_same_place(&split(text), at, &split(other));
        let twice = "never mind thanks never mind";
        assert_eq!(find(twice, 3, "never mind tanks never mind"), Some(3));
        assert_eq!(find(twice, 3, "never mind never mind"), Some(2));
        // The last two words stand for something else that was said behind the command.
        let thanks = "try again thank you computer";
        assert_eq!(find(thanks, 0, "try don't try again"), Some(0));
        assert_eq!(find(thanks, 0, "try again don't send it"), Some(0));
        assert_eq!(find("try again", 0, "cry don't try again"), Some(2));
        // Nobody can tell which of the two it is.
        assert_eq!(find("never mind", 0, "never mind never mind"), Some(0));
        assert_eq!(find("never mind", 0, ""), None);
    }
}
