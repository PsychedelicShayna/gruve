//! Letters for speech whose words are not known yet.
//!
//! They look like English that has been shaken: the same letters, as often as usual, in no
//! order. A letter depends only on the seed, its place and the time, so that the same moment
//! always gives the same picture.

use gruve_events::SegId;

/// How long unknown letters stand before they are drawn anew.
pub const REDRAW_MS: u64 = 500;

/// When the unknown letters that stand `now` are replaced.
pub fn next_drawing(now: u64) -> u64 {
    (now / REDRAW_MS + 1) * REDRAW_MS
}

const SPACE_WEIGHT: u64 = 1750;

/// How often each character occurs, next to 1750 spaces.
const WEIGHTS: [(char, u64); 45] = [
    ('e', 1000),
    ('t', 730),
    ('a', 650),
    ('o', 610),
    ('i', 560),
    ('n', 560),
    ('s', 510),
    ('h', 490),
    ('r', 480),
    ('d', 340),
    ('l', 330),
    ('u', 230),
    ('c', 220),
    ('m', 195),
    ('w', 190),
    ('f', 180),
    ('g', 160),
    ('y', 160),
    ('p', 155),
    ('b', 120),
    ('v', 80),
    ('k', 62),
    ('x', 12),
    ('j', 10),
    ('q', 8),
    ('z', 6),
    (',', 90),
    ('.', 85),
    ('\'', 30),
    ('"', 20),
    ('-', 15),
    ('?', 15),
    ('!', 8),
    (':', 6),
    (';', 4),
    ('0', 4),
    ('1', 4),
    ('2', 4),
    ('3', 4),
    ('4', 4),
    ('5', 4),
    ('6', 4),
    ('7', 4),
    ('8', 4),
    ('9', 4),
];

const UPPER_CASE_PERCENT: u64 = 4;

const fn weight_of_marks() -> u64 {
    let mut sum = 0;
    let mut index = 0;

    while index < WEIGHTS.len() {
        sum += WEIGHTS[index].1;
        index += 1;
    }

    sum
}

const MARKS_WEIGHT: u64 = weight_of_marks();

/// Scrambles numbers into one that looks random (the finaliser of SplitMix64).
pub fn scrambled(numbers: [u64; 4]) -> u64 {
    numbers.into_iter().fold(0, |state, number| {
        let mut mixed = (state ^ number).wrapping_add(0x9e37_79b9_7f4a_7c15);
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    })
}

/// The unknown letters of one piece of speech at one moment.
#[derive(Clone, Copy)]
pub struct Unknown {
    seed: u64,
    seg: SegId,
    drawing: u64,
}

impl Unknown {
    pub fn new(seed: u64, seg: SegId, now_ms: u64) -> Unknown {
        Unknown {
            seed,
            seg,
            drawing: now_ms / REDRAW_MS,
        }
    }

    /// Whether the dice say space, before the rule that no two stand together. That rule
    /// removes some, so the dice ask for a few more: a share s needs s / (1 - s).
    fn wants_space(self, index: usize) -> bool {
        let dice = scrambled([self.seed, self.seg.0, self.drawing, index as u64 * 2]);
        index > 0 && dice % MARKS_WEIGHT < SPACE_WEIGHT
    }

    /// The letter at a place, or a space.
    pub fn letter(self, index: usize) -> char {
        let spaces_wanted = (0..=index)
            .rev()
            .take_while(|place| self.wants_space(*place))
            .count();
        if spaces_wanted % 2 == 1 {
            return ' ';
        }
        self.mark(index)
    }

    /// The letter at a place where no space may stand.
    pub fn mark(self, index: usize) -> char {
        let dice = scrambled([self.seed, self.seg.0, self.drawing, index as u64 * 2 + 1]);
        let mut left = dice % MARKS_WEIGHT;
        let mut chosen = 'e';

        for (letter, weight) in WEIGHTS {
            if left < weight {
                chosen = letter;
                break;
            }
            left -= weight;
        }

        if (dice >> 40) % 100 < UPPER_CASE_PERCENT {
            return chosen.to_ascii_uppercase();
        }
        chosen
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRAWN: usize = 200_000;

    fn drawn(seed: u64, now_ms: u64) -> Vec<char> {
        let unknown = Unknown::new(seed, SegId(3), now_ms);
        (0..DRAWN).map(|index| unknown.letter(index)).collect()
    }

    #[test]
    fn letters_are_as_frequent_as_in_english() {
        let letters = drawn(7, 0);
        let share = |wanted: char| {
            let found = letters
                .iter()
                .filter(|letter| letter.to_ascii_lowercase() == wanted)
                .count();
            found as f64 / DRAWN as f64
        };
        let all = (SPACE_WEIGHT + MARKS_WEIGHT) as f64;

        assert!((share(' ') - SPACE_WEIGHT as f64 / all).abs() < 0.005);
        for (letter, weight) in WEIGHTS {
            let expected = weight as f64 / all;
            assert!(
                (share(letter) - expected).abs() < 0.005,
                "{letter:?} is drawn {} instead of {expected}",
                share(letter)
            );
        }
    }

    #[test]
    fn spaces_never_stand_first_or_together() {
        let letters = drawn(11, 0);

        assert_ne!(letters[0], ' ');
        assert!(letters.windows(2).all(|pair| pair != [' ', ' ']));
    }

    #[test]
    fn all_letters_change_every_half_second_and_not_before() {
        assert_eq!(drawn(5, 1000), drawn(5, 1499));
        assert_ne!(drawn(5, 1499), drawn(5, 1500));
        assert_ne!(drawn(5, 1000), drawn(6, 1000));
    }
}
