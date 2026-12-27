//! Explicit instructions for how to handle the next few speech pauses.
//! A sequence lives in memory only. Silence can discard it, never submit it.

use super::words;

pub(super) const PAUSE_MS: u64 = 30_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Mode {
    Together,
    Each,
}

impl Mode {
    pub fn status(self) -> &'static str {
        match self {
            Self::Together => {
                "Collecting instructions. Say “end sequence” to send them or “cancel” to discard."
            }
            Self::Each => "Listening for the next step. Say “end sequence” when finished.",
        }
    }
}

/// Only recognise a direction at the start of an addressed order. Keep everything
/// after the direction exactly as recognised, including case and negations.
pub(super) fn begin(text: &str) -> Option<(Mode, &str)> {
    let parts = [
        (
            Mode::Together,
            &[
                "listen to all the instructions i m about to give you first",
                "listen to all the instructions i am about to give you first",
                "listen to all the instructions first",
                "listen to all my instructions first",
                "listen to all instructions first",
                "listen to everything first",
                "listen first",
                "wait for all the instructions",
                "wait for all instructions",
                "wait until i say go",
            ][..],
        ),
        (
            Mode::Each,
            &[
                "execute as i give you instructions",
                "execute as i give them to you",
                "execute as i speak",
                "execute as i go",
                "do it as i go",
                "carry out the following sequence",
            ][..],
        ),
    ];
    let tokens = words::plain(text);
    let (tokens, extra) = tokens
        .strip_prefix("please ")
        .map_or((tokens.as_str(), 0), |s| (s, 1));
    for (mode, prefixes) in parts {
        for prefix in prefixes {
            if tokens == *prefix
                || tokens
                    .strip_prefix(prefix)
                    .is_some_and(|s| s.starts_with(' '))
            {
                let tail = words::after(text, prefix.split_whitespace().count() + extra);
                return Some((mode, tail));
            }
        }
    }
    None
}

pub(super) fn finish(words: &str) -> bool {
    matches!(
        words,
        "that s all"
            | "that is all"
            | "thats all"
            | "that s everything"
            | "end sequence"
            | "end the sequence"
            | "finish sequence"
            | "go"
            | "go ahead"
            | "execute now"
            | "send it"
            | "submit"
            | "over"
    )
}

/// Eager steps are for a small set of reversible desktop requests and
/// observations. Other instructions are collected until the person finishes.
/// The assistant still receives the entire step and checks its actual meaning.
pub(super) fn independent(words: &str) -> bool {
    if super::glance::request(words, true).is_some() {
        return true;
    }
    // Recognise complete steps. An extra target, conjunction or qualifier
    // keeps the whole instruction together until the person explicitly ends it.
    let mut parts = words.split_whitespace().peekable();
    while matches!(
        parts.peek(),
        Some(&"please" | &"now" | &"then" | &"next" | &"first")
    ) {
        parts.next();
    }
    let parts = parts.collect::<Vec<_>>();
    let number = |s: &str| {
        matches!(
            s,
            "one" | "two" | "three" | "four" | "five" | "six" | "seven" | "eight" | "nine" | "ten"
        ) || s
            .parse::<u8>()
            .is_ok_and(|n| (1..=99).contains(&n) && s == n.to_string())
    };
    match parts.as_slice() {
        ["move", "this" | "the", "window", "to", "workspace", n]
        | [
            "move",
            "the",
            "current" | "focused",
            "window",
            "to",
            "workspace",
            n,
        ]
        | ["switch", "to", "workspace", n] => number(n),
        ["full", "screen", "this" | "the", "window"]
        | ["full", "screen", "the", "current" | "focused", "window"]
        | ["fullscreen" | "restore", "this" | "the", "window"]
        | [
            "fullscreen" | "restore",
            "the",
            "current" | "focused",
            "window",
        ]
        | ["exit", "full", "screen"]
        | ["exit", "fullscreen"]
        | ["focus", "the", "terminal" | "editor" | "browser" | "window"]
        | ["focus", "left" | "right" | "up" | "down"]
        | ["scroll", "up" | "down"]
        | ["zoom", "in" | "out"]
        | [
            "open",
            "the" | "that",
            "screenshot" | "image" | "picture",
            "in",
            "feh",
        ]
        | [
            "look",
            "at",
            "the" | "that",
            "picture" | "image" | "screenshot" | "window",
        ]
        | [
            "look",
            "at",
            "the",
            "top" | "bottom" | "upper" | "lower",
            "left" | "right",
        ]
        | ["take", "a", "screenshot"] => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_operations_and_compound_requests_wait() {
        for request in [
            "look at the invoice and pay it",
            "focus the terminal and run the deployment",
            "scroll down then click agree",
            "move this window to workspace 2 then send it",
            "focus the browser unless i say otherwise",
            "move this file to the trash",
            "move the file to the window",
            "restore the backups",
            "open the image after i finish",
            "look at this and save the changes",
            "full screen the current window then close the editor",
        ] {
            assert!(!independent(request), "{request}");
        }
        for request in [
            "move the window to workspace 2",
            "open that screenshot in feh",
            "look at the top left",
        ] {
            assert!(independent(request), "{request}");
        }
    }

    #[test]
    fn only_leading_directions_and_no_rewriting_the_order() {
        let text =
            "Please listen to all the instructions I’m about to give you first. Open A-b.png.";
        assert_eq!(begin(text), Some((Mode::Together, "Open A-b.png.")));
        assert_eq!(begin("Listen first!"), Some((Mode::Together, "")));
        assert_eq!(
            begin("Execute as I speak, look left."),
            Some((Mode::Each, "look left."))
        );
        assert_eq!(begin("Don't execute as I speak."), None);
        assert_eq!(begin("Tell me what listen first means."), None);
        assert_eq!(begin("Listen firstly."), None);
    }
}
