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
