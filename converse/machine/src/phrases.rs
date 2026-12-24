//! The phrases GRUVE understands by itself, without the assistant or the judge.
//!
//! Only words count. Punctuation and capitals come from a recogniser that may guess wrong.

use gruve_events::Command;

const WAKE_PHRASES: &[&[&str]] = &[
    &["computer"],
    &["number", "one"],
    &["number", "1"],
    &["no", "1"],
];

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
    pub(crate) fn is_unnamed_yes(&self) -> bool {
        let command = Command::Approve;
        *self
            == Meaning::Command {
                command,
                by_name: false,
            }
    }
}

struct Word {
    /// Lower case, without punctuation.
    plain: String,
    /// Where it ends in the original text.
    end: usize,
}

/// Everything that is no letter, digit or apostrophe separates words, with or without a space, but
/// a sign can belong to a number: "number -1" and "number 1.5" do not call GRUVE.
fn split_into_words(text: &str) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    let mut is_inside = false;

    let mut characters = text.char_indices().peekable();
    let mut before = ' ';
    while let Some((place, character)) = characters.next() {
        let last = std::mem::replace(&mut before, character);
        let is_apostrophe = matches!(character, '\'' | '’');
        let is_before_digit = characters.peek().is_some_and(|(_, it)| it.is_numeric());
        // In "number-1" it is a hyphen, but no other sign is one.
        let is_in_number = is_before_digit
            && match character {
                '.' | ',' if last.is_numeric() => true,
                '.' | '-' => !last.is_alphanumeric(),
                '+' | '−' => true,
                _ => false,
            };
        if !character.is_alphanumeric() && !is_apostrophe && !is_in_number {
            is_inside = false;
            continue;
        }

        if !is_inside {
            is_inside = true;
            words.push(Word {
                plain: String::new(),
                end: place,
            });
        }
        if let Some(word) = words.last_mut() {
            word.end = place + character.len_utf8();
            match is_apostrophe {
                true => word.plain.push('\''),
                false => word.plain.extend(character.to_lowercase()),
            }
        }
    }

    words
}

fn starts_with(words: &[Word], phrase: &[&str]) -> bool {
    words.len() >= phrase.len()
        && phrase
            .iter()
            .zip(words)
            .all(|(expected, word)| word.plain == *expected)
}

fn starts_with_wake_phrase(words: &[Word]) -> bool {
    WAKE_PHRASES.iter().any(|phrase| starts_with(words, phrase))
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
        .find(|phrase| ends_with(&words[..at], phrase))
    {
        at -= phrase.len();
        endings.push(at);
    }

    endings
}

fn find_command(words: &[Word], beginnings: &[usize]) -> Option<Command> {
    let endings = find_endings(words);

    COMMANDS.iter().find_map(|(phrase, command)| {
        let is_whole_content = beginnings.iter().any(|begin| {
            endings
                .iter()
                .any(|end| end.checked_sub(*begin) == Some(phrase.len()))
                && starts_with(&words[*begin..], phrase)
        });
        is_whole_content.then_some(*command)
    })
}

/// Leaves out what ends the sentence before, but no sign that belongs to the next word.
fn skip_separators(text: &str) -> &str {
    text.trim_start_matches(SEPARATORS).trim()
}

/// Whether the text asks for an explanation and says nothing else.
pub(crate) fn wants_words(text: &str) -> bool {
    matches!(
        understand(text),
        Meaning::Command {
            command: Command::Explain,
            ..
        }
    )
}

/// The words alone, for comparing two texts.
pub(crate) fn list_words(text: &str) -> Vec<String> {
    let words = split_into_words(text).into_iter();
    words.map(|word| word.plain).collect()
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

/// Whether the last word can be the first one of this command. The words before it can have been
/// misheard.
pub(crate) fn ends_with_beginning(text: &str, wanted: Command) -> bool {
    let words = split_into_words(text);
    let mut commands = COMMANDS.iter().filter(|(_, command)| *command == wanted);
    let is_begun = |phrase: &[&str]| phrase.len() > 1 && ends_with(&words, &phrase[..1]);
    commands.any(|(phrase, _)| is_begun(phrase))
}

/// Whether this only leads in to something, as in "Yes. Computer," or in silence.
pub(crate) fn is_lead_in(text: &str) -> bool {
    let words = split_into_words(text);
    find_beginnings(&words).contains(&words.len())
}

/// Whether anything is said besides calling GRUVE. "Yes" can be an answer, with the name or not.
pub(crate) fn has_content(text: &str) -> bool {
    let words = split_into_words(text);
    let calls = (0..words.len()).any(|at| starts_with_wake_phrase(&words[at..]));
    let is_only_a_call = calls && find_beginnings(&words).contains(&words.len());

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
        let by_name = (0..words.len()).any(|at| starts_with_wake_phrase(&words[at..]));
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
            ("Number one, make it so.", Command::Approve, true),
            ("Don’t", Command::Refuse, false),
            ("Computer,stop", Command::Stop, true),
            ("Never mind.", Command::NeverMind, false),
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
    fn a_number_with_a_sign_or_a_decimal_point_is_no_name() {
        let texts = [
            "Number -1, do it.",
            "Number −1, do it.",
            "Number +1, do it.",
            "No +1, yes",
            "Number 1.5, do it.",
            "Number 1,5, do it.",
            "Number .1, do it.",
        ];
        for text in texts {
            assert_eq!(understand(text), Meaning::Order, "{text}");
        }
        let by_name = Meaning::Command {
            command: Command::Approve,
            by_name: true,
        };
        for text in ["Number-1, do it.", "No.1, do it.", "Number 1. Do it."] {
            assert_eq!(understand(text), by_name, "{text}");
        }
        // Otherwise "1500" would lack a word that "1,500" has.
        for text in ["Pay 1500", "Pay 1,500", "Pay 1.500"] {
            assert_eq!(list_words(text).len(), 2, "{text}");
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
