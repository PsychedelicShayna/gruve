//! Whether a repaired order still says what was said.
//!
//! It cannot know what somebody meant. It catches what would do harm: a number, a "not" or a
//! condition that is gone, new or somewhere else, an answer in place of the order, and an order
//! that became much shorter or longer.

use std::collections::HashMap;

/// Each of these can turn an order into another one, so none may be lost, added or moved.
const DECISIVE: [&str; 27] = [
    "not", "no", "never", "none", "nothing", "without", "only", "except", "unless", "if", "until",
    "before", "after", "or", "all", "every", "left", "right", "up", "down", "what", "who", "when",
    "where", "why", "how", "which",
];

const FILLERS: [&str; 7] = ["uh", "um", "uhm", "er", "erm", "hm", "hmm"];

/// How recognisers write them without the apostrophe.
const CONTRACTIONS: [&str; 12] = [
    "dont", "doesnt", "didnt", "isnt", "arent", "wasnt", "cant", "couldnt", "wont", "wouldnt",
    "shouldnt", "havent",
];

fn read_small_number(word: &str) -> Option<u64> {
    let small = [
        "zero",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
    ];
    let tens = [
        "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
    ];
    let find = |names: &[&str]| names.iter().position(|name| *name == word);
    let small = find(&small).map(|place| place as u64);
    small.or_else(|| find(&tens).map(|place| 10 * (place as u64 + 2)))
}

fn spell_out(word: String) -> Vec<String> {
    match word.as_str() {
        // They sound the same, so one is often a repair of the other.
        "write" => vec!["right".to_owned()],
        contraction if CONTRACTIONS.contains(&contraction) => {
            let verb = contraction.trim_end_matches("nt");
            vec![verb.to_owned(), "not".to_owned()]
        }
        _ => vec![word],
    }
}

/// Lower case, without punctuation, with "not" as a word of its own.
fn split_into_words(text: &str) -> Vec<String> {
    let text = text.to_lowercase().replace('’', "'");
    let text = text.replace("n't", " not").replace("cannot", "ca not");
    let characters: Vec<char> = text.chars().collect();
    let mut words = vec![String::new()];
    for (place, character) in characters.iter().enumerate() {
        let is_digit = |place: Option<usize>| {
            place
                .and_then(|place| characters.get(place))
                .is_some_and(|it| it.is_ascii_digit())
        };
        let last = words.last_mut().unwrap();
        // "250ms" is a number and a unit.
        let is_same_kind = last
            .chars()
            .last()
            .is_none_or(|it| it.is_ascii_digit() == character.is_ascii_digit());
        if character.is_alphanumeric() && is_same_kind {
            last.push(*character);
        } else if character.is_alphanumeric() {
            words.push(character.to_string());
        } else if *character == ',' && is_digit(place.checked_sub(1)) && is_digit(Some(place + 1)) {
            // "1,500" is one number.
        } else {
            words.push(String::new());
        }
    }
    words.retain(|word| !word.is_empty() && !FILLERS.contains(&word.as_str()));
    words.into_iter().flat_map(spell_out).collect()
}

/// A number from words such as "two hundred fifty", and how many words it takes.
fn read_number(words: &[String]) -> Option<(u64, usize)> {
    if let Ok(number) = words.first()?.parse() {
        return Some((number, 1));
    }

    let (mut done, mut current, mut length) = (0, 0, 0);
    let mut last_small = None;
    for (place, word) in words.iter().enumerate() {
        let scale = match word.as_str() {
            "hundred" => 100,
            "thousand" => 1_000,
            "million" => 1_000_000,
            _ => 1,
        };
        if scale > 1 {
            // "A hundred", but nothing after "forty of the".
            if place == 0 {
                current = 1;
            }
            if scale == 100 {
                current *= 100;
            } else {
                done += current * scale;
                current = 0;
            }
            last_small = None;
        } else if let Some(small) = read_small_number(word) {
            // "Twenty five" is one number, "five five" and "twenty twenty" are two.
            let goes_on = match last_small {
                None => current % 100 == 0,
                Some(last) => last >= 20 && last % 10 == 0 && (1..10).contains(&small),
            };
            if !goes_on {
                break;
            }
            current += small;
            last_small = Some(small);
        } else {
            break;
        }
        length = place + 1;
    }
    (length > 0).then_some((done + current, length))
}

/// The words of a text with every number in digits. The name "number one" is not a number.
fn read(text: &str) -> Vec<String> {
    let words = split_into_words(text);
    let mut read: Vec<String> = Vec::new();
    let mut rest = words.as_slice();
    while let Some(word) = rest.first() {
        let is_name = matches!(word.as_str(), "number" | "no")
            && rest.get(1).is_some_and(|next| next == "one" || next == "1");
        if is_name {
            rest = &rest[2..];
            continue;
        }
        let (word, length) = match read_number(rest) {
            Some((number, length)) => (number.to_string(), length),
            None => (word.clone(), 1),
        };
        rest = &rest[length..];
        // Said twice by accident. Numbers are often repeated on purpose.
        let is_number = word.starts_with(|it: char| it.is_ascii_digit());
        if is_number || read.last() != Some(&word) {
            read.push(word);
        }
    }
    read
}

/// All digits one after the other, so that "twenty twenty six" is "2026", and "seven thirty" is
/// "7:30".
fn list_digits(words: &[String]) -> String {
    let is_number = |word: &&String| word.starts_with(|it: char| it.is_ascii_digit());
    words.iter().filter(is_number).cloned().collect()
}

fn list_decisive(words: &[String]) -> Vec<&str> {
    let words = words.iter().map(String::as_str);
    words.filter(|word| DECISIVE.contains(word)).collect()
}

/// How many words of the first text are not in the second.
fn count_missing(these: &[String], those: &[String]) -> usize {
    let mut left: HashMap<&str, usize> = HashMap::new();
    for word in those {
        *left.entry(word).or_default() += 1;
    }
    let mut missing = 0;
    for word in these {
        match left.get_mut(word.as_str()) {
            Some(count) if *count > 0 => *count -= 1,
            _ => missing += 1,
        }
    }
    missing
}

/// Whether the second text can only be a repair of the first.
pub fn says_the_same(heard: &str, repaired: &str) -> bool {
    let (heard, repaired) = (read(heard), read(repaired));
    // One misheard word in a short order, and up to a quarter of a longer one.
    let allowed = 1 + heard.len() / 4;
    list_digits(&heard) == list_digits(&repaired)
        && list_decisive(&heard) == list_decisive(&repaired)
        && count_missing(&heard, &repaired) <= allowed
        && count_missing(&repaired, &heard) <= allowed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repair_is_accepted() {
        for (heard, repaired) in [
            ("paws the video", "Pause the video."),
            (
                "uh press press left three times wait 250 ms and um take a picture",
                "Press left 3 times, wait 250ms, and take a picture.",
            ),
            ("Number one, dont close it", "Number one, don't close it."),
            (
                "wait two hundred fifty milliseconds",
                "Wait 250 milliseconds.",
            ),
            ("press the write arrow", "Press the right arrow."),
            ("you cannot miss it", "You can't miss it."),
            ("meet at seven thirty", "Meet at 7:30."),
            ("the year twenty twenty six", "The year 2026."),
            ("it costs fifteen hundred", "It costs 1,500."),
            ("a hundred and five pages", "A hundred and five pages."),
            ("go left no right", "Go left, no, right."),
        ] {
            assert!(says_the_same(heard, repaired), "{heard:?} -> {repaired:?}");
        }
    }

    #[test]
    fn a_change_is_refused() {
        for (heard, repaired) in [
            // Numbers.
            ("press left three times", "Press left four times."),
            ("press left three times", "Press left."),
            ("press left", "Press left once, then 2 times right."),
            ("wait a bit", "Wait 5 seconds."),
            // What is forbidden, and under which condition.
            ("do not send it", "Do send it."),
            ("send it", "Don't send it."),
            ("close it only if it is saved", "Close it. It is saved."),
            ("go left no right", "Go right."),
            (
                "save it before you close it",
                "Close it before you save it, after.",
            ),
            // An answer.
            (
                "what is the capital of France",
                "The capital of France is Paris.",
            ),
            ("how late is it", "I cannot know that."),
            (
                "find that thread",
                "Sure! I will look for that thread now and tell you.",
            ),
            // Much is gone.
            (
                "open the letter read it aloud and then write an answer to my sister",
                "Open the letter.",
            ),
            ("find that thread", ""),
        ] {
            assert!(!says_the_same(heard, repaired), "{heard:?} -> {repaired:?}");
        }
    }

    #[test]
    fn numbers_are_read_from_words() {
        for (text, digits) in [
            ("two hundred fifty", "250"),
            ("one thousand two hundred", "1200"),
            ("three million", "3000000"),
            ("five five five", "555"),
            ("2.5 or two point five", "2525"),
            ("ninety nine red ones", "99"),
            ("a hundred", "100"),
        ] {
            assert_eq!(list_digits(&read(text)), digits, "{text}");
        }
    }
}
