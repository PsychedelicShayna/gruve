//! The phrases GRUVE understands by itself, without the assistant or the judge.
//!
//! Only words count. Punctuation and capitals come from a recogniser that may guess wrong.

use std::ops::Range;

use gruve_events::Command;

const WAKE_PHRASES: &[&[&str]] = &[
    &["computer"],
    &["number", "one"],
    &["number", "1"],
    &["no", "1"],
];

/// They turn round what follows, as every word with "n't" at its end does.
const DENIALS: &[&str] = &["dont", "not", "never", "cannot", "without"];

const LEAD_IN_WORDS: &[&str] = &[
    "hey", "ok", "okay", "alright", "right", "yes", "yeah", "yep", "so", "well", "um", "uh", "and",
];

const END_PHRASES: &[&[&str]] = &[
    &["over"],
    &["submit"],
    &["thank", "you"],
    &["thanks"],
    &["will", "you"],
    &["number", "one"],
];

/// This can stand behind a command too. But it ends no order: "could you please" goes on.
const PLEASE: &[&[&str]] = &[&["please"]];

/// What can stand between two sentences.
const SEPARATORS: &[char] = &['.', ',', ':', ';', '!', '?', '…', '—', '–', ')', '"', '”'];

const FRESH: &[&str] = &["fresh", "conversation"];

const COMMANDS: &[(&[&str], Command)] = &[
    (&["stop"], Command::Stop),
    (&["cancel", "that"], Command::Stop),
    (&["never", "mind"], Command::NeverMind),
    (&["try", "again"], Command::TryAgain),
    (&["send", "it"], Command::TryAgain),
    (FRESH, Command::Fresh),
    (&["compact", "yourself"], Command::Compact),
    (&["please", "compact", "yourself"], Command::Compact),
    (
        &["please", "compact", "this", "conversation"],
        Command::Compact,
    ),
    (&["compact", "this", "conversation"], Command::Compact),
    (&["explain"], Command::Explain),
    (&["why"], Command::Explain),
    (&["yes"], Command::Approve),
    (&["do", "it"], Command::Approve),
    (&["go", "ahead"], Command::Approve),
    (&["make", "it", "so"], Command::Approve),
    (&["no"], Command::Refuse),
    (&["don't"], Command::Refuse),
];

/// What a complete utterance means to GRUVE itself.
#[derive(Debug, PartialEq)]
pub(crate) enum Meaning<'a> {
    /// It is exactly one of the instant commands, with or without GRUVE's name.
    Command {
        command: Command,
        by_name: bool,
    },
    /// It asks for a fresh conversation, and this is the first order in it.
    FreshThen(&'a str),
    Order,
}

impl Meaning<'_> {
    pub(crate) fn is_command(&self, wanted: Command) -> bool {
        matches!(self, Meaning::Command { command, .. } if *command == wanted)
    }

    /// Whether it is a "yes" or "no" without GRUVE's name.
    pub(crate) fn is_unnamed_reply(&self) -> bool {
        matches!(
            self,
            Meaning::Command {
                command: Command::Approve | Command::Refuse,
                by_name: false,
            }
        )
    }
}

struct Word {
    /// Lower case, without punctuation.
    plain: String,
    /// Where it begins and ends in the original text.
    begin: usize,
    end: usize,
    /// It is no part of a larger number, an amount or a sum, as the "1" in "-1", "$1" or "1.5" is.
    stands_alone: bool,
}

/// Every sign that a recogniser writes for an apostrophe.
const APOSTROPHES: &[char] = &['\'', '’', '‘', 'ʼ', 'ʻ', '′', '´', '`', '＇'];

/// Behind a number these can mean inches. They can also close a quotation, but in doubt a number is
/// not GRUVE's name.
const DOUBLE_QUOTES: &[char] = &['"', '”'];

/// Everything that is no letter or digit separates words, with or without a space. Only an apostrophe
/// inside a word belongs to it. At its beginning or end it is a quotation mark.
fn split_into_words(text: &str) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    let mut is_inside = false;

    for (place, character) in text.char_indices() {
        let is_apostrophe = APOSTROPHES.contains(&character);
        if is_apostrophe && is_inside {
            // Two in a row are one that was written twice.
            if let Some(word) = words.last_mut().filter(|it| !it.plain.ends_with('\'')) {
                word.plain.push('\'');
            }
            continue;
        }
        if is_apostrophe || !character.is_alphanumeric() {
            is_inside = false;
            continue;
        }

        if !is_inside {
            is_inside = true;
            words.push(Word {
                plain: String::new(),
                begin: place,
                end: place,
                stands_alone: true,
            });
        }
        if let Some(word) = words.last_mut() {
            word.end = place + character.len_utf8();
            word.plain.extend(character.to_lowercase());
        }
    }
    for word in &mut words {
        word.plain.truncate(word.plain.trim_end_matches('\'').len());
    }

    let begins: Vec<_> = words.iter().map(|word| word.begin).skip(1).collect();
    let ends = begins.into_iter().chain([text.len()]);
    let mut before = 0;
    for (word, next) in words.iter_mut().zip(ends) {
        let after = &text[word.end..next];
        // In 1' and 1" the sign says what is counted, also with a space before it.
        let sign = after.trim_start();
        let is_sign = sign.starts_with(APOSTROPHES) || sign.starts_with(DOUBLE_QUOTES);
        let is_measure = word.plain.ends_with(char::is_numeric) && is_sign;
        word.stands_alone =
            is_plain_gap(&text[before..word.begin]) && ends_plainly(after) && !is_measure;
        before = word.end;
    }
    words
}

/// Whether nothing but a space, a full stop or a hyphen leads to the next word, as in "No. 1" and
/// "number-one".
fn is_plain_gap(gap: &str) -> bool {
    gap == "-" || gap.strip_prefix('.').unwrap_or(gap).trim().is_empty()
}

/// Whether a number is over before this, as "1." is, but not "1%" or "1/2". In "1.5" the "5" is a
/// word of its own, and no command has it.
fn ends_plainly(gap: &str) -> bool {
    let is_sign = |it: char| APOSTROPHES.contains(&it) || matches!(it, '-' | '(');
    let is_plain = |it: char| it.is_whitespace() || SEPARATORS.contains(&it) || is_sign(it);
    gap.chars().all(is_plain)
}

/// Whether a "1" in it belongs to another number, so that it can be no part of GRUVE's name.
pub(crate) fn has_other_number(text: &str) -> bool {
    let mut words = split_into_words(text).into_iter();
    words.any(|word| word.plain == "1" && !word.stands_alone)
}

/// "One" is only looked for in GRUVE's name.
fn starts_with(words: &[Word], phrase: &[&str]) -> bool {
    let is_expected = |(expected, word): (&&str, &Word)| {
        word.plain == *expected && (word.stands_alone || !matches!(*expected, "one" | "1"))
    };
    words.len() >= phrase.len() && phrase.iter().zip(words).all(is_expected)
}

fn starts_with_wake_phrase(words: &[Word]) -> bool {
    WAKE_PHRASES.iter().any(|phrase| starts_with(words, phrase))
}

fn has_wake_phrase(words: &[Word]) -> bool {
    (0..words.len()).any(|at| starts_with_wake_phrase(&words[at..]))
}

fn ends_with(words: &[Word], phrase: &[&str]) -> bool {
    words.len() >= phrase.len() && starts_with(&words[words.len() - phrase.len()..], phrase)
}

/// The places where the content may begin: after no, some or all lead-in words and wake phrases.
/// Whoever gets no answer calls again. All places are tried, because "yes" is a lead-in word and
/// also a command.
fn find_beginnings(words: &[Word]) -> Vec<usize> {
    let mut beginnings = vec![0];
    let mut at = 0;

    loop {
        let rest = &words[at..];
        let mut wake_phrases = WAKE_PHRASES.iter();
        if let Some(phrase) = wake_phrases.find(|phrase| starts_with(rest, phrase)) {
            at += phrase.len();
        } else if LEAD_IN_WORDS.iter().any(|word| starts_with(rest, &[word])) {
            at += 1;
        } else {
            return beginnings;
        }
        beginnings.push(at);
    }
}

/// The places where the content may end: before no, some or all end phrases. GRUVE's name at the
/// end is one of them.
fn find_endings(words: &[Word]) -> Vec<usize> {
    let mut endings = vec![words.len()];
    let mut at = words.len();

    while let Some(phrase) = END_PHRASES
        .iter()
        .chain(WAKE_PHRASES)
        .chain(PLEASE)
        .find(|phrase| ends_with(&words[..at], phrase))
    {
        at -= phrase.len();
        endings.push(at);
    }

    endings
}

fn find_command(words: &[Word], beginnings: &[usize]) -> Option<Command> {
    let endings = find_endings(words);
    let mut commands = COMMANDS.iter().map(|(_, command)| *command);
    commands.find(|command| is_only(words, beginnings, &endings, *command))
}

/// Whether the words are this command and nothing else. Whoever is in a hurry says it more than
/// once, as in "Stop! Computer, stop!", and a "no" can lead in to a stop.
fn is_only(words: &[Word], beginnings: &[usize], endings: &[usize], wanted: Command) -> bool {
    let phrases = COMMANDS.iter().filter(|(_, command)| *command == wanted);
    // Where the command can begin, and where it was said. A recogniser can repeat a word without end,
    // so every place is looked at once.
    let mut can_begin = vec![false; words.len() + 1];
    let mut is_said = can_begin.clone();
    beginnings.iter().for_each(|at| can_begin[*at] = true);

    for at in 0..words.len() {
        let rest = &words[at..];
        if is_said[at] {
            // "Stop, Computer, will you? Stop!"
            let ends = END_PHRASES.iter().chain(WAKE_PHRASES).chain(PLEASE);
            let ends = ends.filter(|it| starts_with(rest, it));
            ends.for_each(|it| is_said[at + it.len()] = true);
            let again = find_beginnings(rest).into_iter();
            again.for_each(|it| can_begin[at + it] = true);
        }
        if !can_begin[at] {
            continue;
        }
        let said = phrases.clone().filter(|(it, _)| starts_with(rest, it));
        for end in said.map(|(phrase, _)| at + phrase.len()) {
            if endings.contains(&end) {
                return true;
            }
            is_said[end] = true;
        }
        let is_no = wanted == Command::Stop && starts_with(rest, &["no"]);
        if is_no || starts_with(rest, &["yes"]) {
            is_said[at + 1] = true;
        }
    }
    false
}

/// Leaves out what ends the sentence before, but no sign that belongs to the next word.
fn skip_separators(text: &str) -> &str {
    text.trim_start_matches(SEPARATORS).trim()
}

/// Whether the text is this command and says nothing else.
pub(crate) fn is_command(text: &str, wanted: Command) -> bool {
    matches!(understand(text), Meaning::Command { command, .. } if command == wanted)
}

/// Whether the text asks for an explanation and says nothing else.
pub(crate) fn wants_words(text: &str) -> bool {
    is_command(text, Command::Explain)
}

/// The words alone, for comparing two texts.
pub(crate) fn list_words(text: &str) -> Vec<String> {
    let words = split_into_words(text).into_iter();
    words.map(|word| word.plain).collect()
}

/// The text from one word to another, with the signs around it.
pub(crate) fn cut_words(text: &str, range: Range<usize>) -> &str {
    let words = split_into_words(text);
    let begin = match range.start {
        0 => 0,
        start => words[start - 1].end,
    };
    let end = words.get(range.end).map_or(text.len(), |it| it.begin);
    &text[begin..end.max(begin)]
}

/// Whether each of these words can be a part of this command, or lead in to it, or follow it. A text
/// with any other word is not that command, whatever stands around it.
pub(crate) fn fits_into(text: &str, wanted: Command) -> bool {
    let is_around = |word: &str| {
        let mut phrases = WAKE_PHRASES.iter().chain(END_PHRASES).chain(PLEASE);
        phrases.any(|phrase| phrase.contains(&word))
    };
    let words = split_into_words(text);
    words.iter().all(|word| {
        let word = word.plain.as_str();
        is_word_of(word, wanted) || LEAD_IN_WORDS.contains(&word) || is_around(word)
    })
}

/// Whether anything is said, and GRUVE's name is not in it.
pub(crate) fn is_unnamed(text: &str) -> bool {
    let words = split_into_words(text);
    !words.is_empty() && !has_wake_phrase(&words)
}

/// Whether any of these words is a part of this command.
pub(crate) fn has_word_of(text: &str, wanted: Command) -> bool {
    let words = split_into_words(text);
    words.iter().any(|word| is_word_of(&word.plain, wanted))
}

/// Whether this word turns round what follows, and is no part of the command itself.
pub(crate) fn is_denial(word: &str, wanted: Command) -> bool {
    (DENIALS.contains(&word) || word.ends_with("n't")) && !is_word_of(word, wanted)
}

/// How often these words turn something round. "No, no" does it once, and "No. 1" is a name.
pub(crate) fn count_denials(words: &[String]) -> usize {
    let is_any_denial = |at: &usize| {
        let word = words[*at].as_str();
        let next = words.get(at + 1).map(String::as_str);
        match word {
            "no" => !matches!(next, Some("no" | "1")),
            _ => DENIALS.contains(&word) || word.ends_with("n't"),
        }
    };
    (0..words.len()).filter(is_any_denial).count()
}

fn is_word_of(word: &str, wanted: Command) -> bool {
    let mut commands = COMMANDS.iter().filter(|(_, command)| *command == wanted);
    commands.any(|(phrase, _)| phrase.contains(&word))
}

/// Whether the machine waits for every answer about what was said before it obeys this. It allows,
/// takes back or sends something, so nothing that is still to come may say otherwise.
pub(crate) fn needs_every_answer(command: Command) -> bool {
    use Command::{Approve, NeverMind, TryAgain};
    matches!(command, Approve | NeverMind | TryAgain)
}

/// The command that this text is, if it has to wait like that.
pub(crate) fn find_waiting_command(text: &str) -> Option<Command> {
    match understand(text) {
        Meaning::Command { command, .. } => Some(command).filter(|it| needs_every_answer(*it)),
        _ => None,
    }
}

/// Whether somebody has only begun to say this command, as in "Computer, fresh" or "never".
pub(crate) fn begins_command(text: &str, wanted: Command) -> bool {
    let words = split_into_words(text);
    let beginnings = find_beginnings(&words);
    let is_begun = |phrase: &[&str]| {
        let ends_behind = |begin: usize| begin + 1 == words.len();
        let mut beginnings = beginnings.iter();
        phrase.len() > 1 && beginnings.any(|it| ends_behind(*it) && words[*it].plain == phrase[0])
    };
    let mut commands = COMMANDS.iter().filter(|(_, command)| *command == wanted);
    commands.any(|(phrase, _)| is_begun(phrase))
}

/// Every place where this command begins in the text, whatever else is there. The last time can go on
/// behind the end of it.
pub(crate) fn find_first_words(text: &str, wanted: Command) -> Vec<usize> {
    let words = split_into_words(text);
    let is_begun = |at: &usize| {
        let rest = &words[*at..];
        let mut commands = COMMANDS.iter().filter(|(_, command)| *command == wanted);
        commands.any(|(phrase, _)| starts_with(rest, &phrase[..phrase.len().min(rest.len())]))
    };
    (0..words.len()).filter(is_begun).collect()
}

pub(crate) fn count_beginnings(text: &str, wanted: Command) -> usize {
    find_first_words(text, wanted).len()
}

/// Every place where this command begins and is said to its end.
pub(crate) fn find_sayings(words: &[String], wanted: Command) -> Vec<usize> {
    let is_said = |at: &usize| {
        let mut commands = COMMANDS.iter().filter(|(_, command)| *command == wanted);
        let rest = &words[*at..];
        commands.any(|(phrase, _)| rest.iter().take(phrase.len()).eq(phrase.iter()))
    };
    (0..words.len()).filter(is_said).collect()
}

/// Whether this only leads in to something, as in "Yes. Computer," or in silence.
pub(crate) fn is_lead_in(text: &str) -> bool {
    let words = split_into_words(text);
    find_beginnings(&words).contains(&words.len())
}

/// Whether anything is said besides calling GRUVE. "Yes" can be an answer, with the name or not.
pub(crate) fn has_content(text: &str) -> bool {
    let words = split_into_words(text);
    let is_only_a_call = has_wake_phrase(&words) && find_beginnings(&words).contains(&words.len());

    let is_command = matches!(understand(text), Meaning::Command { .. });
    is_command || (!words.is_empty() && !is_only_a_call)
}

/// The phrase that ends an order, if the text ends with one and says something before it.
pub(crate) fn find_end_phrase(text: &str) -> Option<String> {
    let words = split_into_words(text);
    let phrase = END_PHRASES
        .iter()
        .find(|phrase| ends_with(&words, phrase))?;
    (words.len() > phrase.len()).then(|| phrase.join(" "))
}

/// Reads a complete utterance the way GRUVE itself understands it.
pub(crate) fn understand(text: &str) -> Meaning<'_> {
    let words = split_into_words(text);
    let beginnings = find_beginnings(&words);

    if let Some(command) = find_command(&words, &beginnings) {
        let by_name = has_wake_phrase(&words);
        return Meaning::Command { command, by_name };
    }

    let after_fresh = beginnings
        .iter()
        .find(|begin| starts_with(&words[**begin..], FRESH))
        .map(|begin| words[begin + FRESH.len() - 1].end);
    match after_fresh {
        Some(end) => Meaning::FreshThen(skip_separators(&text[end..])),
        None => Meaning::Order,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_cut_between_its_words() {
        let text = "Play it. No, $1. Do it.";
        assert_eq!(cut_words(text, 0..2), "Play it. ");
        assert_eq!(cut_words(text, 2..4), ". No, $1. ");
        assert_eq!(cut_words(text, 4..6), ". Do it.");
        assert_eq!(cut_words(text, 6..6), ".");
        assert_eq!(cut_words("", 0..0), "");
    }

    #[test]
    fn a_command_may_be_wrapped_in_politeness() {
        let commands = [
            ("Stop.", Command::Stop, false),
            ("Computer, stop!", Command::Stop, true),
            ("Computer. Computer, stop!", Command::Stop, true),
            ("stop, number one", Command::Stop, true),
            (
                "Okay, Number One. Cancel that. Thank you.",
                Command::Stop,
                true,
            ),
            ("try. Again", Command::TryAgain, false),
            ("send it, over", Command::TryAgain, false),
            ("Fresh conversation, thanks", Command::Fresh, false),
            ("yes", Command::Approve, false),
            ("yes, do it", Command::Approve, false),
            ("Yes, please.", Command::Approve, false),
            ("Number one, make it so.", Command::Approve, true),
            ("Don’t", Command::Refuse, false),
            ("‘Donʼt.’", Command::Refuse, false),
            ("'Stop'", Command::Stop, false),
            ("Stop, stop!", Command::Stop, false),
            ("Stop! Computer, stop. Cancel that!", Command::Stop, true),
            ("No, no, stop!", Command::Stop, false),
            ("No! Computer, stop!", Command::Stop, true),
            ("Stop, will you? Stop!", Command::Stop, false),
            ("Stop, thank you, thanks. Stop!", Command::Stop, false),
            ("Yes, thank you. Stop!", Command::Stop, false),
            ("Stop, Computer. Will you stop?", Command::Stop, true),
            ("No, no, no.", Command::Refuse, false),
            ("Yes, do it, do it. Thanks.", Command::Approve, false),
            ("Computer,stop", Command::Stop, true),
            ("Never mind.", Command::NeverMind, false),
            ("Never mind. Yes, never mind!", Command::NeverMind, false),
            ("Computer, why?", Command::Explain, true),
            ("number-one: do it", Command::Approve, true),
            ("No. 1, do it.", Command::Approve, true),
            ("Do it, No. 1!", Command::Approve, true),
            ("Stop, number 1", Command::Stop, true),
            ("Stop, computer.", Command::Stop, true),
        ];
        for (text, command, by_name) in commands {
            let meaning = Meaning::Command { command, by_name };
            assert_eq!(understand(text), meaning, "{text}");
        }
    }

    #[test]
    fn a_word_can_turn_a_command_round() {
        let is_denied = |text: &str, wanted| {
            let words = list_words(text);
            words.iter().any(|it| is_denial(it, wanted))
        };
        let denials = [
            "don't",
            "'Don’t'",
            "“‘Donʼt’”",
            "didn`t",
            "Don''t",
            "Do not",
            "cannot",
        ];
        for text in denials {
            assert!(is_denied(text, Command::NeverMind), "{text}");
        }
        // A quotation mark alone is no word, and one at the end is no part of it.
        assert_eq!(
            list_words("' the dogs' “'Stop,'” '"),
            ["the", "dogs", "stop"]
        );
        // The word is a part of this command, but not of the other one.
        assert!(!is_denied("never mind", Command::NeverMind));
        assert!(is_denied("never mind", Command::TryAgain));
    }

    #[test]
    fn another_number_is_no_name() {
        let texts = [
            "Number -1, do it.",
            "Number −1, do it.",
            "Number +1, do it.",
            "No − 1, yes.",
            "No, $1. Do it.",
            "No, 1. Do it.",
            "Number 1.5, do it.",
            "Number 1,5, do it.",
            "Number 1 - 5, do it.",
            "Number .1, do it.",
            "Number ,1, do it.",
            "Number 1%, do it.",
            "Number 1 €, do it.",
            "Number 1/2, do it.",
            "Do it, number 1%",
            "Number 1,- €, do it.",
            "Number 1.– €, do it.",
            "Number 1 (%), do it.",
            "Number, one. Do it.",
            "No. 1', do it.",
            "No. 1'', do it.",
            "No. 1\", do it.",
            "No. 1”, do it.",
            "No. 1 ', do it.",
            "No. 1 \", do it.",
            "No. 1\u{202f}′, do it.",
            "No. 1′, do it.",
            "Number 1’, do it.",
        ];
        for text in texts {
            let is_named = matches!(understand(text), Meaning::Command { by_name: true, .. });
            assert!(!is_named, "{text}");
        }
        for text in [
            "Number-1, do it.",
            "No.1, do it.",
            "Number 1. Do it.",
            "Number one: do it.",
            "Number one - do it.",
            "'Number one', do it.",
            "‘Number one’, do it.",
        ] {
            let by_name = Meaning::Command {
                command: Command::Approve,
                by_name: true,
            };
            assert_eq!(understand(text), by_name, "{text}");
        }
    }

    #[test]
    fn a_command_inside_a_longer_order_is_part_of_the_order() {
        let orders = [
            "stop the kitchen timer",
            "do it tomorrow",
            "explain the first one",
            "never mind the dog",
            "yes, the second one",
            "computer",
            "number one, thank you",
            "",
            "what is a fresh conversation",
        ];
        for text in orders {
            assert_eq!(understand(text), Meaning::Order, "{text}");
        }
    }

    #[test]
    fn a_fresh_conversation_can_begin_with_an_order() {
        let first_orders = [
            (
                "Number one. Fresh conversation. Look up the Tide tables, over",
                "Look up the Tide tables, over",
            ),
            ("Fresh conversation. $50 in euros?", "$50 in euros?"),
            (
                "Fresh conversation: ~/notes.txt, read it",
                "~/notes.txt, read it",
            ),
            ("Fresh conversation.Find a train", "Find a train"),
            (
                "Fresh conversation:-5 degrees in Fahrenheit?",
                "-5 degrees in Fahrenheit?",
            ),
        ];
        for (text, order) in first_orders {
            assert_eq!(understand(text), Meaning::FreshThen(order), "{text}");
        }
    }

    #[test]
    fn calling_alone_says_nothing_yet() {
        for text in ["", "Computer.", "Hey, computer!", "Right. Number one"] {
            assert!(!has_content(text), "{text}");
        }
        for text in [
            "Yes.",
            "Computer. Yes.",
            "Yes, No. 1",
            "Yes, computer.",
            "Okay",
            "Computer, lights",
            "number",
        ] {
            assert!(has_content(text), "{text}");
        }
    }

    #[test]
    fn an_end_phrase_needs_something_to_end() {
        let phrases = [
            ("Open the door. Thank you.", Some("thank you")),
            ("open the door, over", Some("over")),
            ("Will you open the door, will you?", Some("will you")),
            ("What is that, number. One.", Some("number one")),
            ("Over.", None),
            ("hand it over to me", None),
        ];
        for (text, phrase) in phrases {
            assert_eq!(find_end_phrase(text).as_deref(), phrase, "{text}");
        }
    }
}
