//! Finds the place of every letter in rows of equal width.

/// A place on the grid. A column may be a fraction while a letter moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub row: usize,
    pub column: f32,
}

/// The place that is `cells` after the very first one.
pub fn place_after(cells: f32, columns: usize) -> Place {
    let row = (cells / columns as f32).floor();
    Place {
        row: row as usize,
        column: cells - row * columns as f32,
    }
}

/// How many cells a place is after the very first one.
pub fn cell_at(place: Place, columns: usize) -> f32 {
    (place.row * columns) as f32 + place.column
}

/// Where a text stands, counted in cells from the very first one.
pub struct Wrapped {
    pub cells: Vec<usize>,
    /// The first cell after the text.
    pub end: usize,
}

/// Lays out `text` from the cell `begin`. A word that does not fit goes to the next row; one
/// that is longer than a row is cut.
pub fn wrap_words(text: &[char], begin: usize, columns: usize) -> Wrapped {
    let mut cells = Vec::with_capacity(text.len());
    let mut next = begin;

    for word in text.split_inclusive(|letter| *letter == ' ') {
        let visible = word.iter().filter(|letter| **letter != ' ').count();
        let column = next % columns;
        if column + visible > columns && visible <= columns {
            next += columns - column;
        }

        for letter in word {
            // At the start of a row a space would indent it. It hides under the last letter.
            let swallowed = *letter == ' ' && next.is_multiple_of(columns) && next > begin;
            if swallowed {
                cells.push(next - 1);
                continue;
            }

            cells.push(next);
            next += 1;
        }
    }

    Wrapped { cells, end: next }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrapped(text: &str, begin: usize, columns: usize) -> Wrapped {
        let letters: Vec<char> = text.chars().collect();
        wrap_words(&letters, begin, columns)
    }

    #[test]
    fn a_word_that_does_not_fit_starts_the_next_row() {
        let layout = wrapped("one three", 0, 8);

        assert_eq!(layout.cells, [0, 1, 2, 3, 8, 9, 10, 11, 12]);
        assert_eq!(layout.end, 13);
    }

    #[test]
    fn a_full_row_does_not_push_a_space_into_the_next() {
        let layout = wrapped("four more", 0, 4);

        assert_eq!(layout.cells, [0, 1, 2, 3, 3, 4, 5, 6, 7]);
        assert_eq!(layout.end, 8);
    }

    #[test]
    fn a_word_longer_than_a_row_is_cut() {
        assert_eq!(wrapped("abcdef", 2, 4).cells, [2, 3, 4, 5, 6, 7]);
    }
}
