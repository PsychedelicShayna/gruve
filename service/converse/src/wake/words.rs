//! Only a leading address can open a turn. Preserve the rest verbatim, including
//! punctuation, negation and the case of a file or program name.

use gruve_events::Phrase;

fn next(text: &str) -> (&str, &str) {
    let text = text.trim_start_matches(|c: char| !c.is_alphanumeric());
    let end = text
        .find(|c: char| !c.is_alphanumeric())
        .unwrap_or(text.len());
    text.split_at(end)
}

pub(super) fn plain(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

pub(super) fn after(mut text: &str, count: usize) -> &str {
    for _ in 0..count {
        text = next(text).1;
    }
    text.trim_start_matches(|c: char| c.is_whitespace() || ",.!?:;…—–".contains(c))
}

pub(super) fn address(text: &str) -> Option<(Phrase, &str)> {
    let (mut first, mut rest) = next(text);
    if matches!(
        first.to_ascii_lowercase().as_str(),
        "hey" | "okay" | "ok" | "hello"
    ) {
        (first, rest) = next(rest);
    }
    let phrase = match first.to_ascii_lowercase().as_str() {
        "computer" => Phrase::Computer,
        "number" | "no" => {
            let (number, remaining) = next(rest);
            if number != "1"
                && !(first.eq_ignore_ascii_case("number") && number.eq_ignore_ascii_case("one"))
            {
                return None;
            }
            // "Number 1.5" and "number one’s first example" are mentions.
            if remaining
                .strip_prefix('.')
                .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit()))
            {
                return None;
            }
            rest = remaining;
            Phrase::NumberOne
        }
        _ => return None,
    };
    if rest.starts_with(['\'', '’']) {
        return None;
    }
    let order = rest.trim_start_matches(|c: char| c.is_whitespace() || ",.!?:;…—–".contains(c));
    let (after, _) = next(order);
    let after = after.to_ascii_lowercase();
    let reference = match phrase {
        Phrase::Computer => matches!(
            after.as_str(),
            "science"
                | "scientists"
                | "programming"
                | "engineering"
                | "games"
                | "vision"
                | "hardware"
                | "software"
                | "screen"
                | "systems"
                | "mouse"
                | "keyboard"
        ),
        Phrase::NumberOne => matches!(
            after.as_str(),
            "on" | "in"
                | "of"
                | "reason"
                | "priority"
                | "thing"
                | "rule"
                | "problem"
                | "fan"
                | "choice"
        ),
    };
    let punctuated = rest
        .trim_start()
        .starts_with([',', '!', ':', '?', '.', '—']);
    if reference
        || !punctuated
            && matches!(
                after.as_str(),
                "is" | "was" | "has" | "had" | "that" | "and" | "or" | "means" | "refers"
            )
    {
        return None;
    }
    Some((phrase, order))
}

pub(super) fn follow_up(words: &str) -> bool {
    // A connector alone says nothing about the addressee. Even after one,
    // require a complete, recognisable follow-up rather than a matching prefix.
    let words = ["now ", "and then ", "instead "]
        .iter()
        .find_map(|prefix| words.strip_prefix(prefix))
        .unwrap_or(words);
    let words = words.strip_prefix("please ").unwrap_or(words);
    matches!(
        words,
        "why"
            | "why not"
            | "how"
            | "again"
            | "read it"
            | "read that"
            | "repeat that"
            | "go on"
            | "continue"
            | "go back"
            | "undo"
            | "undo that"
            | "restore this window"
            | "restore the window"
            | "exit full screen"
            | "exit fullscreen"
            | "do it again"
            | "do that again"
            | "what happened"
            | "what did you do"
            | "what went wrong"
            | "tell me more"
            | "try again"
            | "never mind"
            | "thank you"
            | "thanks"
            | "more"
            | "say that again"
            | "go ahead"
            | "explain"
            | "explain it"
            | "explain that"
            | "explain what happened"
            | "can you explain"
            | "could you explain"
            | "elaborate"
            | "elaborate on that"
            | "repeat"
            | "repeat it"
            | "read it aloud"
            | "read it to me"
            | "read it out loud"
            | "why did you do that"
            | "why didn t that work"
            | "why can t you"
            | "restore the current window"
            | "full screen the current window"
            | "full screen this window"
    )
}

/// Give an unfinished thought room to continue. The detector has already waited
/// through most of a second of silence before the final text arrives.
pub(super) fn silence_ms(words: &str) -> u64 {
    let end = words.split_whitespace().next_back().unwrap_or_default();
    if matches!(
        end,
        "a" | "an"
            | "the"
            | "to"
            | "of"
            | "on"
            | "in"
            | "at"
            | "from"
            | "with"
            | "without"
            | "and"
            | "or"
            | "but"
            | "if"
            | "until"
            | "when"
            | "after"
            | "before"
            | "that"
            | "which"
            | "called"
            | "named"
            | "then"
            | "please"
            | "move"
            | "delete"
            | "remove"
            | "close"
            | "following"
    ) {
        3_500
    } else if words.split_whitespace().any(|w| {
        matches!(
            w,
            "delete" | "erase" | "remove" | "close" | "send" | "replace" | "overwrite"
        )
    }) {
        1_900
    } else {
        950
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_preserve_the_instruction() {
        for name in ["No. 1", "Number-one", "NUMBER 1", "Hey, number one"] {
            assert_eq!(
                address(&format!("{name}. Full screen the current window")),
                Some((Phrase::NumberOne, "Full screen the current window"))
            );
        }
        assert_eq!(
            address("Okay computer, don't touch A-1.txt!"),
            Some((Phrase::Computer, "don't touch A-1.txt!"))
        );
        assert_eq!(
            address("Computer, is it ready?"),
            Some((Phrase::Computer, "is it ready?"))
        );
        assert_eq!(address("Computer?"), Some((Phrase::Computer, "")));
    }

    #[test]
    fn mentions_are_not_orders() {
        for text in [
            "my computer",
            "The number one song",
            "Computer science is fun.",
            "Number one on my list",
            "Computer’s mouse",
            "No one can tell.",
            "Number 1.5",
            "Computers",
            "Computerized",
            "Number 11",
            "Number one thing I want to say",
            "Hey, computer vision",
            "computer was on",
            "number one is...",
            "",
        ] {
            assert_eq!(address(text), None, "{text:?}");
        }
    }

    #[test]
    fn allow_a_longer_pause_after_a_fragment_or_a_risky_verb() {
        assert!(silence_ms("full screen the current window") < 1100);
        assert!(silence_ms("close the window") > 1500);
        assert!(silence_ms("please delete the") > 3000);
    }
}
