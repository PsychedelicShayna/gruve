//! Reads a text as a row of words that can be compared: without capitals and commas, with numbers in
//! digits, and with "not" as a word of its own.

/// What stands behind a word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Mark {
    None,
    /// A comma, a colon or a dash.
    Pause,
    /// The end of a sentence or a line.
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Word,
    /// `is_spelled`: said in words, such as "twenty five".
    Number {
        is_spelled: bool,
    },
    /// A file, an address, a time, an ordinal or a sign, letter for letter.
    Exact,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Word {
    pub text: String,
    /// With capitals, if some stand behind the first letter. "REPORT" can be the name of a file.
    pub capitals: Option<String>,
    pub kind: Kind,
    pub mark: Mark,
}

const FILLERS: [&str; 7] = ["uh", "um", "uhm", "er", "erm", "hm", "hmm"];

/// The verbs of "don't" and its like. Recognisers often leave the apostrophe out.
const NEGATED: [(&str, &str); 23] = [
    ("aint", "ain"),
    ("arent", "are"),
    ("cannot", "can"),
    ("cant", "can"),
    ("couldnt", "could"),
    ("darent", "dare"),
    ("didnt", "did"),
    ("doesnt", "does"),
    ("dont", "do"),
    ("hadnt", "had"),
    ("hasnt", "has"),
    ("havent", "have"),
    ("isnt", "is"),
    ("mightnt", "might"),
    ("mustnt", "must"),
    ("neednt", "need"),
    ("oughtnt", "ought"),
    ("shant", "shall"),
    ("shouldnt", "should"),
    ("wasnt", "was"),
    ("werent", "were"),
    ("wont", "will"),
    ("wouldnt", "would"),
];

const SMALL: [&str; 20] = [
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

const TENS: [&str; 8] = [
    "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];

const ORDINALS: [&str; 12] = [
    "first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth", "tenth",
    "eleventh", "twelfth",
];

/// Units, each with the ways to write it behind a number.
const UNITS: [&[&str]; 9] = [
    &["ms", "millisecond", "milliseconds"],
    &["s", "sec", "secs", "second", "seconds"],
    &["min", "mins", "minute", "minutes"],
    &["h", "hour", "hours"],
    &["px", "pixel", "pixels"],
    &["MB", "megabyte", "megabytes"],
    &["GB", "gigabyte", "gigabytes"],
    &["dollar", "dollars"],
    &["times", "time"],
];

/// These can stand inside the name of a file, an address, a date or a time.
fn is_joint(character: char) -> bool {
    matches!(
        character,
        '.' | '/' | '\\' | '_' | '@' | ':' | '~' | '-' | '+' | '=' | '&'
    )
}

fn is_apostrophe(character: char) -> bool {
    matches!(character, '\'' | '’' | '‘')
}

/// How far the piece reaches that begins with the first character: a word, a number or a name such
/// as "Documents/Taxes.txt", without the full stop behind it.
fn measure_piece(rest: &[char]) -> usize {
    let mut length = 0;
    while let Some(&character) = rest.get(length) {
        let next = rest.get(length + 1);
        let goes_on = match character {
            it if it.is_alphanumeric() => true,
            it if is_apostrophe(it) => length > 0 && next.is_some_and(|it| it.is_alphanumeric()),
            ',' => {
                length > 0
                    && rest[length - 1].is_ascii_digit()
                    && next.is_some_and(char::is_ascii_digit)
            }
            // "Wait...and stop" are three words.
            it if is_joint(it) => {
                let behind = &rest[length..];
                let next = behind.iter().find(|it| !is_joint(**it));
                !behind.starts_with(&['.'; 3]) && next.is_some_and(|it| it.is_alphanumeric())
            }
            _ => false,
        };
        if !goes_on {
            break;
        }
        length += 1;
    }
    length
}

/// Whether the commas of "1,500" only group its digits.
fn is_grouped(digits: &str) -> bool {
    let mut groups = digits.split(',');
    let first = groups.next().unwrap_or_default();
    (1..=3).contains(&first.len()) && groups.all(|group| group.len() == 3)
}

/// Splits "250ms" and "7:30pm" behind the number.
fn split_behind_digits(piece: &str) -> (&str, &str) {
    let length = piece
        .find(|it: char| it.is_alphabetic())
        .unwrap_or(piece.len());
    piece.split_at(length)
}

#[derive(Default)]
struct Reader {
    words: Vec<Word>,
}

impl Reader {
    fn add(&mut self, text: impl Into<String>, kind: Kind) {
        self.words.push(Word {
            text: text.into(),
            capitals: None,
            kind,
            mark: Mark::None,
        });
    }

    /// Marks what was read last.
    fn mark(&mut self, mark: Mark) {
        if let Some(last) = self.words.last_mut() {
            last.mark = last.mark.max(mark);
        }
    }

    /// "MW" is a billion times "mW". Without capitals there is nothing to confuse.
    fn is_abbreviated_unit(&self, written: &str) -> bool {
        let is_behind_a_number = self
            .words
            .last()
            .is_some_and(|it| it.mark == Mark::None && matches!(it.kind, Kind::Number { .. }));
        is_behind_a_number
            && written.chars().count() <= 3
            && written.contains(char::is_uppercase)
            && !matches!(written, "I" | "A" | "AM" | "PM")
    }

    fn add_letters(&mut self, letters: &str) {
        let written: String = letters.chars().filter(|it| !is_apostrophe(*it)).collect();
        let word = written.to_lowercase();
        if word.is_empty() || FILLERS.contains(&word.as_str()) {
            return;
        }
        match NEGATED.iter().find(|(negated, _)| *negated == word) {
            Some((_, verb)) => {
                self.add(*verb, Kind::Word);
                self.add("not", Kind::Word);
            }
            None if self.is_abbreviated_unit(&written) => self.add(written, Kind::Exact),
            None => {
                self.add(word, Kind::Word);
                let has_capitals = written.chars().skip(1).any(char::is_uppercase);
                self.words.last_mut().unwrap().capitals = has_capitals.then_some(written);
            }
        }
    }

    /// Letters and digits without anything between them, such as "250ms" or "mp3".
    fn add_plain(&mut self, piece: &str) {
        let (digits, letters) = split_behind_digits(piece);
        let is_ordinal = matches!(letters, "st" | "nd" | "rd" | "th");
        if !digits.is_empty() && is_ordinal {
            return self.add(piece, Kind::Exact);
        }
        let mut rest = piece;
        while let Some(first) = rest.chars().next() {
            let is_digit = first.is_ascii_digit();
            let length = rest.find(|it: char| it.is_ascii_digit() != is_digit);
            let (part, behind) = rest.split_at(length.unwrap_or(rest.len()));
            match is_digit {
                true => self.add(part, Kind::Number { is_spelled: false }),
                false => self.add_letters(part),
            }
            rest = behind;
        }
    }

    fn add_piece(&mut self, piece: &str) {
        if !piece.contains(|it| is_joint(it) || it == ',') {
            return self.add_plain(piece);
        }
        if matches!(piece.to_lowercase().as_str(), "a.m" | "p.m") {
            return self.add_letters(&piece.replace('.', ""));
        }

        // "1.50", "1,500.50" or "2.5x".
        let (number, letters) = split_behind_digits(piece);
        let (whole, decimals) = number.split_once('.').unwrap_or((number, "0"));
        let is_digits = |text: &str| !text.is_empty() && text.chars().all(|it| it.is_ascii_digit());
        if is_digits(&whole.replace(',', "")) && is_digits(decimals) && is_grouped(whole)
            || is_digits(whole) && is_digits(decimals)
        {
            self.add(number, Kind::Number { is_spelled: false });
            return self.add_piece_behind(letters);
        }
        // "1,2" are two numbers.
        if let Some((first, others)) = piece.split_once(',') {
            self.add_piece(first);
            self.mark(Mark::Pause);
            return self.add_piece(others);
        }
        // "7:30pm".
        let is_time = |(hour, minute): (&str, &str)| is_digits(hour) && is_digits(minute);
        if number.split_once(':').is_some_and(is_time) {
            self.add(number, Kind::Exact);
            return self.add_piece_behind(letters);
        }
        let has_only_hyphens = !piece.contains(|it| is_joint(it) && it != '-');
        if has_only_hyphens && piece.contains(char::is_alphabetic) {
            let is_number = |part: &str| read_small_number(&part.to_lowercase()).is_some();
            if piece.split('-').all(is_number) {
                return piece.split('-').for_each(|part| self.add_plain(part));
            }
            // "Re-sign" is not "resign", but a sentence can begin with it.
            return self.add(piece.to_lowercase(), Kind::Exact);
        }
        self.add(piece, Kind::Exact);
    }

    fn add_piece_behind(&mut self, letters: &str) {
        if !letters.is_empty() {
            self.add_piece(letters);
        }
    }
}

fn begins_with_a_digit(rest: &[char]) -> bool {
    let first = rest.iter().find(|it| **it != ' ');
    first.is_some_and(char::is_ascii_digit)
}

/// Everything in its order. Signs that mean something are words too.
fn split(text: &str) -> Vec<Word> {
    let characters: Vec<char> = text.chars().collect();
    let mut reader = Reader::default();
    let mut place = 0;
    while let Some(&character) = characters.get(place) {
        let rest = &characters[place..];
        let next = rest.get(1).copied().unwrap_or(' ');
        let follows_a_space = place == 0
            || !(characters[place - 1].is_alphanumeric() || characters[place - 1] == '.');
        let dots = rest.iter().take_while(|it| **it == '.').count();
        // "/etc", "~/notes", ".config" and "../notes", but not "...and".
        let is_path = matches!(character, '/' | '~' | '.' | '\\') && follows_a_space && dots < 3;
        if character.is_alphanumeric() || is_path {
            let length = measure_piece(rest);
            if length > 0 {
                let piece: String = rest[..length].iter().collect();
                reader.add_piece(&piece);
                place += length;
                // "No. 1".
                let behind = &characters[place..];
                let is_number = piece.eq_ignore_ascii_case("no")
                    && behind.first() == Some(&'.')
                    && begins_with_a_digit(&behind[1..]);
                if is_number {
                    reader.words.pop();
                    reader.add("number", Kind::Word);
                    place += 1;
                }
                continue;
            }
        }
        place += 1;
        match character {
            // Also "- 3".
            '-' | '–' | '—' if begins_with_a_digit(&rest[1..]) => {
                reader.add("minus", Kind::Exact);
            }
            '\n' | '.' | '!' | '?' | ';' | '…' => reader.mark(Mark::End),
            ',' | ':' | '—' | '–' => reader.mark(Mark::Pause),
            '-' if !next.is_alphanumeric() && next != '-' && next != '.' => {
                reader.mark(Mark::Pause);
            }
            it if it.is_whitespace() => {}
            '-' => reader.add("minus", Kind::Exact),
            '+' => reader.add("plus", Kind::Exact),
            '%' => reader.add("percent", Kind::Word),
            '&' => reader.add("and", Kind::Word),
            '#' if next.is_ascii_digit() => reader.add("number", Kind::Word),
            '$' if next.is_ascii_digit() => {
                let length = measure_piece(&rest[1..]);
                let amount: String = rest[1..=length].iter().collect();
                reader.add_piece(&amount);
                reader.add("dollar", Kind::Exact);
                place += length;
            }
            it if is_apostrophe(it) || matches!(it, '“' | '”' | '„' | '«' | '»') => {
                reader.add("\"", Kind::Exact);
            }
            it => reader.add(it, Kind::Exact),
        }
    }
    reader.words
}

fn read_small_number(word: &str) -> Option<u64> {
    let find = |names: &[&str]| names.iter().position(|name| *name == word);
    let small = find(&SMALL).map(|place| place as u64);
    small.or_else(|| find(&TENS).map(|place| 10 * (place as u64 + 2)))
}

fn read_scale(word: &str) -> Option<u64> {
    match word {
        "hundred" => Some(100),
        "thousand" => Some(1_000),
        "million" => Some(1_000_000),
        "billion" => Some(1_000_000_000),
        "trillion" => Some(1_000_000_000_000),
        _ => None,
    }
}

/// A number from words such as "two hundred fifty", and how many words it takes.
fn read_whole_number(words: &[Word]) -> Option<(u64, usize)> {
    // A number ends at a comma.
    let end = words.iter().position(|it| it.mark != Mark::None);
    let words = &words[..end.map_or(words.len(), |place| place + 1)];
    let scale_at = |place: usize| words.get(place).and_then(|it| read_scale(&it.text));
    let small_at = |place: usize| words.get(place).and_then(|it| read_small_number(&it.text));

    let first = words.first()?;
    let (mut done, mut current, mut length): (u64, u64, usize) = match first.kind {
        // "A hundred".
        Kind::Word if first.text == "a" && scale_at(1).is_some() => (0, 1, 1),
        // "2 million".
        Kind::Number { .. } if scale_at(1).is_some() => {
            let number: u64 = first.text.parse().ok()?;
            let is_plain = (1..1_000).contains(&number) && first.text == number.to_string();
            is_plain.then_some((0, number, 1))?
        }
        Kind::Word => (0, small_at(0)?, 1),
        _ => return None,
    };
    let mut largest = u64::MAX;
    // What a further small number could be part of.
    let mut last = current;
    loop {
        if let Some(scale) = scale_at(length) {
            if scale == 100 {
                if !(1..100).contains(&current) {
                    break;
                }
                current *= 100;
            } else {
                if current == 0 || scale >= largest {
                    break;
                }
                let Some(sum) = current
                    .checked_mul(scale)
                    .and_then(|it| done.checked_add(it))
                else {
                    break;
                };
                (done, current, largest) = (sum, 0, scale);
            }
            last = 0;
            length += 1;
            continue;
        }
        let Some(small) = small_at(length) else { break };
        let scale_behind = scale_at(length + 1).or_else(|| scale_at(length + 2));
        // The "one" in "one thousand one thousand" begins another number.
        let is_another = scale_behind.is_some_and(|scale| scale > 100 && scale >= largest);
        // "Twenty five" is one number, "five five" and "twenty twenty" are two.
        let goes_on = match last {
            0 => length > 1 && small > 0,
            _ => (20..100).contains(&last) && last % 10 == 0 && (1..10).contains(&small),
        };
        if !goes_on || is_another {
            break;
        }
        current += small;
        last = small;
        length += 1;
    }
    Some((done.checked_add(current)?, length))
}

/// Also reads "two point five".
fn read_number(words: &[Word]) -> Option<(String, usize)> {
    let first = words.first()?;
    let (mut number, mut length) = match read_whole_number(words) {
        Some((number, length)) => (number.to_string(), length),
        None if matches!(first.kind, Kind::Number { .. }) && !first.text.contains(['.', ',']) => {
            (first.text.clone(), 1)
        }
        None => return None,
    };
    let goes_on = |length: usize| words[length - 1].mark == Mark::None;
    let is_point = |word: &Word| word.text == "point" && word.mark == Mark::None;
    if goes_on(length) && words.get(length).is_some_and(is_point) {
        let behind = &words[length + 1..];
        let end = behind.iter().position(|it| it.mark != Mark::None);
        let behind = &behind[..end.map_or(behind.len(), |place| place + 1)];
        // "2 point 25" has all of them in one word.
        let written = behind
            .first()
            .filter(|it| matches!(it.kind, Kind::Number { .. }) && !it.text.contains(['.', ',']));
        let digits = behind.iter().map_while(|it| match it.kind {
            Kind::Word => read_small_number(&it.text).filter(|digit| *digit < 10),
            _ => None,
        });
        let digits: Vec<String> = digits.map(|digit| digit.to_string()).collect();
        let (decimals, count) = match written {
            Some(word) => (word.text.clone(), 1),
            None => (digits.concat(), digits.len()),
        };
        if count > 0 {
            number = format!("{number}.{decimals}");
            length += 1 + count;
        }
    }
    Some((number, length))
}

/// "One hundred and five" can be one number or two, and "one hundred and twenty thousand" even more.
/// Nobody can tell, so all of it stays as it was said. Returns how many words that takes.
fn measure_joined_numbers(words: &[Word], first_length: usize) -> Option<usize> {
    let mut length = first_length;
    loop {
        let is_joined = read_scale(&words[length - 1].text).is_some()
            && words[length - 1].mark == Mark::None
            && words
                .get(length)
                .is_some_and(|it| it.text == "and" && it.mark == Mark::None);
        let next = is_joined.then(|| read_whole_number(&words[length + 1..]));
        let Some((_, more)) = next.flatten() else {
            break;
        };
        length += 1 + more;
    }
    (length > first_length).then_some(length)
}

/// One way to write a word that has several.
fn unify(words: &mut Vec<Word>, mut word: Word) {
    let follows_a_number = words
        .last()
        .is_some_and(|it| matches!(it.kind, Kind::Number { .. }) && it.mark == Mark::None);
    if follows_a_number
        && let Some(names) = UNITS
            .iter()
            .find(|names| names.contains(&word.text.as_str()))
    {
        names[0].clone_into(&mut word.text);
        word.kind = Kind::Exact;
    } else if let Some(place) = ORDINALS.iter().position(|it| *it == word.text) {
        word.text = match place + 1 {
            1 => "1st".to_owned(),
            2 => "2nd".to_owned(),
            3 => "3rd".to_owned(),
            other => format!("{other}th"),
        };
        word.kind = Kind::Exact;
    } else if let Some(count @ ("1" | "2")) = match word.text.as_str() {
        "once" => Some("1"),
        "twice" => Some("2"),
        _ => None,
    } {
        words.push(Word {
            text: count.to_owned(),
            capitals: None,
            kind: Kind::Number { is_spelled: false },
            mark: Mark::None,
        });
        "times".clone_into(&mut word.text);
        word.kind = Kind::Exact;
    }
    words.push(word);
}

pub fn read(text: &str) -> Vec<Word> {
    let split = split(text);
    let mut words = Vec::new();
    let mut rest = split.as_slice();
    while let Some(first) = rest.first() {
        // "No one" is nobody, not a number.
        let is_nobody = first.text == "no"
            && first.mark == Mark::None
            && rest.get(1).is_some_and(|it| it.text == "one");
        let (word, length) = if is_nobody {
            let mark = rest[1].mark;
            let text = "no one".to_owned();
            (
                Word {
                    text,
                    capitals: None,
                    kind: Kind::Exact,
                    mark,
                },
                2,
            )
        } else if let Some((text, length)) = read_number(rest) {
            let joined = measure_joined_numbers(rest, length);
            let length = joined.unwrap_or(length);
            let said = || rest[..length].iter().map(|it| it.text.as_str());
            let is_spelled = first.kind == Kind::Word;
            let word = Word {
                text: joined.map_or(text, |_| said().collect::<Vec<_>>().join(" ")),
                capitals: None,
                kind: match joined {
                    Some(_) => Kind::Exact,
                    None => Kind::Number { is_spelled },
                },
                mark: rest[length - 1].mark,
            };
            (word, length)
        } else {
            (first.clone(), 1)
        };
        unify(&mut words, word);
        rest = &rest[length..];
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(text: &str) -> String {
        let words = read(text);
        let words: Vec<_> = words.iter().map(|it| it.text.as_str()).collect();
        words.join("|")
    }

    #[test]
    fn numbers_are_read_from_words() {
        for (text, words) in [
            ("two hundred fifty", "250"),
            ("one hundred and five", "one hundred and five"),
            ("one thousand two hundred", "1200"),
            ("a hundred and five hundred", "a hundred and five hundred"),
            (
                "one hundred and twenty thousand dollars",
                "one hundred and twenty thousand|dollars",
            ),
            ("one hundred and five and six", "one hundred and five|and|6"),
            ("five and six", "5|and|6"),
            ("three million", "3000000"),
            ("2 million", "2000000"),
            ("one billion", "1000000000"),
            ("fifteen hundred", "1500"),
            ("five five five", "5|5|5"),
            ("twenty twenty six", "20|26"),
            ("one hundred, five", "100|5"),
            ("2.5 or two point five", "2.5|or|2.5"),
            ("two point zero five", "2.05"),
            ("2 point 25", "2.25"),
            ("2 point 5 six", "2.5|6"),
            ("ninety-nine red ones", "99|red|ones"),
            ("a hundred", "100"),
            ("a point", "a|point"),
            ("zero hundred", "0|hundred"),
        ] {
            assert_eq!(show(text), words, "{text}");
        }
    }

    #[test]
    fn a_number_that_is_too_large_stays_in_words() {
        let hundreds = "hundred ".repeat(10);
        assert!(show(&format!("one {hundreds}")).starts_with("100|hundred"));
        let trillions = "one trillion ".repeat(5);
        assert!(show(&trillions).starts_with("1000000000000|1000000000000"));
        assert_eq!(show(&"9".repeat(40)), "9".repeat(40));
        let nines = format!("{}|million", "9".repeat(40));
        assert_eq!(show(&nines.replace('|', " ")), nines);
    }

    #[test]
    fn signs_and_names_stay_whole() {
        for (text, words) in [
            ("$1.50", "1.50|dollar"),
            ("-2 and +2", "minus|2|and|plus|2"),
            ("to - 3 dB", "to|minus|3|dB"),
            ("1 mW, 1 MW, 5 megabytes", "1|mW|1|MW|5|MB"),
            ("5 PM I leave", "5|pm|i|leave"),
            ("Re-sign draft-old", "re-sign|draft-old"),
            ("ninety-nine", "99"),
            ("00123", "00123"),
            ("files 1,2 and 3", "files|1|2|and|3"),
            ("250ms or 10 s", "250|ms|or|10|s"),
            ("at 7:30pm.", "at|7:30|pm"),
            ("open Documents/Taxes.txt.", "open|Documents/Taxes.txt"),
            ("open ~/a, ../b and .config", "open|~/a|../b|and|.config"),
            ("write to me@example.org!", "write|to|me@example.org"),
            ("wait...and stop", "wait|and|stop"),
            ("don’t, wont, cannot", "do|not|will|not|can|not"),
            ("“stop”", "\"|stop|\""),
            ("No. 1, #1, no 1", "number|1|number|1|no|1"),
            ("tell no one", "tell|no one"),
            ("the first, twice", "the|1st|2|times"),
            ("rm -rf --all", "rm|minus|rf|minus|minus|all"),
        ] {
            assert_eq!(show(text), words, "{text}");
        }
    }
}
