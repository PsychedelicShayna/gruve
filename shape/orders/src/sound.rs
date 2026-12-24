//! Whether two words could be mistaken for each other by ear.

/// Common words that sound the same and are written very differently.
const ALIKE: [&[&str]; 14] = [
    &["brake", "break"],
    &["hear", "here"],
    &["hole", "whole"],
    &["hour", "our"],
    &["mail", "male"],
    &["meat", "meet"],
    &["peace", "piece"],
    &["plain", "plane"],
    &["sail", "sale"],
    &["scent", "sent"],
    &["sight", "site"],
    &["tail", "tale"],
    &["threw", "through"],
    &["wait", "weight"],
];

fn is_vowel(letter: char) -> bool {
    matches!(letter, 'a' | 'e' | 'i' | 'o' | 'u' | 'y' | 'w')
}

/// A word can turn into its opposite with one of these.
const PREFIXES: [&str; 6] = ["un", "in", "im", "non", "dis", "re"];

fn find_prefix(word: &str) -> Option<&str> {
    PREFIXES.into_iter().find(|it| word.starts_with(it))
}

/// The consonants as they are said, and whether the word begins with a vowel. "Paws" and "pause"
/// have the same. Two in a row are one sound, but "unanswered" has an "n" more than "answered".
fn list_consonants(word: &str) -> String {
    let letters: Vec<char> = word.chars().collect();
    let mut sounds = String::new();
    let mut place = 0;
    let mut is_behind_vowel = false;
    while let Some(&letter) = letters.get(place) {
        let next = letters.get(place + 1).copied().unwrap_or(' ');
        let (sound, length) = match (letter, next) {
            ('k', 'n') | ('w', 'r') if place == 0 => (None, 1),
            ('p', 'h') => (Some('f'), 2),
            ('s' | 'c', 'h') => (Some('x'), 2),
            ('t', 'h') => (Some('0'), 2),
            // "Night", but "ghost".
            ('g', 'h') if place > 0 => (None, 2),
            ('g', 'h') => (Some('g'), 2),
            ('c', 'e' | 'i' | 'y') | ('z', _) => (Some('s'), 1),
            ('c' | 'q', _) => (Some('k'), 1),
            ('w', _) | ('y', _) if place == 0 => (Some(letter), 1),
            (it, _) if is_vowel(it) => ((place == 0).then_some('a'), 1),
            ('h', _) if place > 0 => (None, 1),
            _ => (Some(letter), 1),
        };
        if let Some(sound) = sound
            && (is_behind_vowel || !sounds.ends_with(sound))
        {
            sounds.push(sound);
        }
        is_behind_vowel = is_vowel(letter);
        place += length;
    }
    sounds
}

/// How many letters have to be replaced, added or left out.
fn count_changes(these: &str, those: &str) -> usize {
    let those: Vec<char> = those.chars().collect();
    let mut row: Vec<usize> = (0..=those.len()).collect();
    for (line, this) in these.chars().enumerate() {
        let mut corner = row[0];
        row[0] = line + 1;
        for (place, that) in those.iter().enumerate() {
            let replaced = corner + usize::from(this != *that);
            corner = row[place + 1];
            row[place + 1] = replaced.min(corner + 1).min(row[place] + 1);
        }
    }
    row[those.len()]
}

/// Whether one is likely the other, misheard. Both in lower case, and without spaces, because
/// "new vim" can be "Neovim".
pub fn sounds_like(heard: &str, repaired: &str) -> bool {
    if heard == repaired {
        return true;
    }
    if ALIKE
        .iter()
        .any(|words| words.contains(&heard) && words.contains(&repaired))
    {
        return true;
    }
    let is_plain = |word: &str| word.len() > 2 && word.chars().all(|it| it.is_ascii_lowercase());
    is_plain(heard)
        && is_plain(repaired)
        && find_prefix(heard) == find_prefix(repaired)
        && 2 * count_changes(heard, repaired) < heard.len().max(repaired.len())
        && list_consonants(heard) == list_consonants(repaired)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_misheard_word_sounds_alike() {
        for (heard, repaired) in [
            ("paws", "pause"),
            ("newvim", "neovim"),
            ("jason", "json"),
            ("gethub", "github"),
            ("there", "their"),
            ("wether", "whether"),
            ("weather", "whether"),
            ("sity", "city"),
            ("than", "then"),
            ("wait", "weight"),
        ] {
            assert!(sounds_like(heard, repaired), "{heard} -> {repaired}");
        }
    }

    #[test]
    fn another_word_does_not() {
        for (heard, repaired) in [
            ("bob", "alice"),
            ("locked", "unlocked"),
            ("import", "export"),
            ("file", "files"),
            ("kill", "call"),
            ("ten", "then"),
            ("he", "she"),
            ("b", "p"),
            ("in", "on"),
            ("me", "my"),
            ("cafe", "café"),
            ("encrypted", "unencrypted"),
            ("answered", "unanswered"),
            ("installed", "uninstalled"),
            ("invited", "uninvited"),
            ("insure", "unsure"),
            ("run", "rerun"),
            ("anddelivered", "undelivered"),
        ] {
            assert!(!sounds_like(heard, repaired), "{heard} -> {repaired}");
            assert!(!sounds_like(repaired, heard), "{repaired} -> {heard}");
        }
    }
}
