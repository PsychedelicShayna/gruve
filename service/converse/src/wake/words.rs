//! Start a new order only with a leading address. Keep negation, punctuation
//! and the case of a file or program name intact.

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

/// A complete, separate word at the front. Preserve the rest exactly, including
/// negation, case and shell punctuation. "Q&A" is not a queue request.
pub(crate) fn route(text: &str) -> Option<(&'static str, &str)> {
    let split = |c: char| c.is_whitespace() || ",:;.!?…–—".contains(c);
    let mut text = text.trim_start();
    if text.split(split).next()?.eq_ignore_ascii_case("please") {
        text = text[6..].trim_start_matches(split);
    }
    let first = text.split(split).next()?;
    let kind = match first.to_ascii_lowercase().as_str() {
        "interrupt" => "interrupt",
        "steer" => "steer",
        "queue" | "cue" | "q" => "queue",
        _ => return None,
    };
    Some((kind, text[first.len()..].trim_start_matches(split)))
}

pub(super) fn address(text: &str) -> Option<(Phrase, &str)> {
    let (mut first, mut rest) = next(text);
    for _ in 0..3 {
        if !matches!(
            first.to_ascii_lowercase().as_str(),
            "hey"
                | "okay"
                | "ok"
                | "hello"
                | "alright"
                | "right"
                | "yes"
                | "yeah"
                | "yep"
                | "so"
                | "well"
                | "um"
                | "uh"
                | "and"
        ) {
            break;
        }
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
        Phrase::Configured => false,
        Phrase::Computer => matches!(
            after.as_str(),
            "science"
                | "repair"
                | "repairs"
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

fn last(text: &str) -> (&str, &str) {
    let text = text.trim_end_matches(|c: char| !c.is_alphanumeric());
    let start = text.trim_end_matches(char::is_alphanumeric).len();
    text.split_at(start)
}

/// “Stop, Computer” always works. A short clarification may also end with a
/// name when a reply is expected. Never turn a mention like “restart my
/// computer” or “delete number one” into an addressed order.
pub(super) fn final_address(text: &str, replying: bool) -> Option<(Phrase, &str)> {
    if let Some(call) = address(text) {
        return Some(call);
    }
    let (before, end) = last(text);
    let (name, before) = if end.eq_ignore_ascii_case("computer") {
        (Phrase::Computer, before)
    } else if end.eq_ignore_ascii_case("one") || end == "1" {
        let (before, first) = last(before);
        if !first.eq_ignore_ascii_case("number")
            && !(end == "1" && first.eq_ignore_ascii_case("no"))
        {
            return None;
        }
        (Phrase::NumberOne, before)
    } else {
        return None;
    };
    let request = before.trim_end_matches(|c: char| c.is_whitespace() || ",.!?:;…—–".contains(c));
    let words = plain(request);
    let interruption = matches!(
        words.as_str(),
        "stop" | "please stop" | "cancel" | "stop talking" | "stop speaking" | "interrupt"
    );
    let question = replying
        && matches!(
            words.strip_prefix("please ").unwrap_or(&words),
            "why"
                | "why is that"
                | "how so"
                | "why not"
                | "explain"
                | "elaborate"
                | "what happened"
                | "what did you do"
                | "go on"
                | "say that again"
                | "explain that"
                | "what went wrong"
                | "tell me more"
        );
    (interruption || question).then_some((name, request))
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
            | "why is that"
            | "how so"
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
    if matches!(
        words.strip_prefix("please ").unwrap_or(words),
        "why is that"
            | "what is that"
            | "explain that"
            | "undo that"
            | "repeat that"
            | "read that"
            | "go on"
    ) {
        return 950;
    }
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
        for name in [
            "No. 1",
            "Number-one",
            "NUMBER 1",
            "Hey, number one",
            "Alright, yes, Number One",
            "Well, uh, right, number one",
        ] {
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
            "Well, uh, right, so, computer, try again",
            "The video says computer, do a thing",
            "my computer",
            "The number one song",
            "Computer science is fun.",
            "Well, computer repair is expensive.",
            "Computer repairs can take a while.",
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
            assert_eq!(final_address(text, true), None, "{text:?}");
        }
    }

    #[test]
    fn a_name_at_the_end_is_for_stopping_or_clarifying() {
        for text in [
            "delete number one",
            "now delete, number one",
            "restart the computer",
            "not now, Computer",
            "Don't stop, computer",
            "Call No. 1",
            "Stop the browser, Computer",
        ] {
            assert_eq!(final_address(text, true), None, "{text}");
        }
        assert_eq!(
            final_address("Please stop, Number One!", false),
            Some((Phrase::NumberOne, "Please stop"))
        );
        assert_eq!(final_address("Why is that, Computer?", false), None);
        assert_eq!(
            final_address("Why is that, Computer?", true),
            Some((Phrase::Computer, "Why is that"))
        );
        assert_eq!(
            final_address("Explain, No. 1.", true),
            Some((Phrase::NumberOne, "Explain"))
        );
    }

    #[test]
    fn allow_a_longer_pause_after_a_fragment_or_a_risky_verb() {
        assert!(silence_ms("full screen the current window") < 1100);
        assert!(silence_ms("close the window") > 1500);
        assert!(silence_ms("why is that") < 1100);
        assert!(silence_ms("close the window that") > 3000);
        assert!(silence_ms("please delete the") > 3000);
    }
}
