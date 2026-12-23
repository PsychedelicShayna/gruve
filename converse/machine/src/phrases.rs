//! The phrases GRUVE understands by itself, without the assistant or the judge.
//!
//! Only words count. Punctuation and capitals come from a recogniser that may guess wrong.

use gruve_events::Command;

const WAKE_PHRASES: &[&[&str]] = &[&["computer"], &["number", "one"]];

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

const FRESH: &[&str] = &["fresh", "conversation"];

const COMMANDS: &[(&[&str], Command)] = &[
    (&["stop"], Command::Stop),
    (&["cancel", "that"], Command::Stop),
    (&["try", "again"], Command::TryAgain),
    (&["send", "it"], Command::TryAgain),
    (FRESH, Command::Fresh),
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

struct Word {
    /// Lower case, without punctuation.
    plain: String,
    /// Where it ends in the original text.
    end: usize,
}

fn make_plain(token: &str) -> String {
    token
        .to_lowercase()
        .replace('’', "'")
        .chars()
        .filter(|character| character.is_alphanumeric() || *character == '\'')
        .collect()
}

fn split_into_words(text: &str) -> Vec<Word> {
    let mut words = Vec::new();
    let mut end = 0;

    for token in text.split_inclusive(char::is_whitespace) {
        end += token.len();
        let plain = make_plain(token);
        if !plain.is_empty() {
            words.push(Word { plain, end });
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

fn ends_with(words: &[Word], phrase: &[&str]) -> bool {
    words.len() >= phrase.len() && starts_with(&words[words.len() - phrase.len()..], phrase)
}

/// The places where the content may begin: after no, some or all lead-in words and one wake
/// phrase. All of them are tried, because "yes" is a lead-in word and also a command.
fn find_beginnings(words: &[Word]) -> Vec<usize> {
    let mut beginnings = vec![0];
    let mut at = 0;
    let mut woken = false;

    loop {
        let rest = &words[at..];
        let wake_phrase = WAKE_PHRASES
            .iter()
            .find(|phrase| !woken && starts_with(rest, phrase));

        if let Some(phrase) = wake_phrase {
            woken = true;
            at += phrase.len();
        } else if LEAD_IN_WORDS.iter().any(|word| starts_with(rest, &[word])) {
            at += 1;
        } else {
            return beginnings;
        }
        beginnings.push(at);
    }
}

/// The places where the content may end: before no, some or all end phrases.
fn find_endings(words: &[Word]) -> Vec<usize> {
    let mut endings = vec![words.len()];
    let mut at = words.len();

    while let Some(phrase) = END_PHRASES
        .iter()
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

/// Reads a complete utterance the way GRUVE itself understands it.
pub(crate) fn understand(text: &str) -> Meaning<'_> {
    let words = split_into_words(text);
    let beginnings = find_beginnings(&words);

    if let Some(command) = find_command(&words, &beginnings) {
        let by_name = (0..words.len()).any(|at| {
            WAKE_PHRASES
                .iter()
                .any(|phrase| starts_with(&words[at..], phrase))
        });
        return Meaning::Command { command, by_name };
    }

    let after_fresh = beginnings
        .iter()
        .find(|begin| starts_with(&words[**begin..], FRESH))
        .map(|begin| words[begin + FRESH.len() - 1].end);
    match after_fresh {
        Some(end) => Meaning::FreshThen(text[end..].trim()),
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
        ];
        for (text, command, by_name) in commands {
            let meaning = Meaning::Command { command, by_name };
            assert_eq!(understand(text), meaning, "{text}");
        }
    }

    #[test]
    fn a_command_inside_a_longer_order_is_part_of_the_order() {
        let orders = [
            "stop the kitchen timer",
            "do it tomorrow",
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
        assert_eq!(
            understand("Number one. Fresh conversation. Look up the Tide tables, over"),
            Meaning::FreshThen("Look up the Tide tables, over")
        );
    }
}
