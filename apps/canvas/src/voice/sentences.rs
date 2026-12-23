//! Cuts text into sentences while it is still being written, so that the voice can start before the end is known.

use super::Sentence;

/// Words whose full stop does not end a sentence.
const SHORT: &[&str] = &["mr", "mrs", "ms", "dr", "st", "vs", "etc", "approx"];
/// Marks that can stand between the end of a sentence and the space after it.
const CLOSING: &[char] = &['"', '”', '’', ')', ']', '»', '」', '』', '）', '*', '_', '`', '~'];
/// Marks of scripts that put no space after a sentence.
const DENSE: &[char] = &['。', '！', '？', '｡'];
/// In letters. An engine takes long for a very long sentence, and it can only be stopped between sentences.
const LONGEST: usize = 320;

#[derive(Debug, Default)]
pub struct Sentences {
    /// How much of the text has been handed out, in bytes and in UTF-16 units.
    done: usize,
    done_utf16: usize,
}

impl Sentences {
    /// The sentences that are complete now. `whole` when nothing will follow, so that the rest counts as one too.
    pub fn next(&mut self, line: &str, text: &str, whole: bool) -> Vec<Sentence> {
        let mut found = vec![];
        // The finished text can differ from the one that was streamed. What was said already cannot be taken back.
        while let Some(length) = text.get(self.done..).and_then(|rest| end(rest, whole)) {
            let piece = &text[self.done..self.done + length];
            let from = self.done_utf16;
            self.done += length;
            self.done_utf16 += piece.encode_utf16().count();
            let text = speakable(piece);
            // A lone dash or smiley cannot be said.
            if text.contains(char::is_alphanumeric) {
                found.push(Sentence { line: line.into(), from, to: self.done_utf16, text });
            }
        }
        found
    }
}

/// The length of the first sentence, with the space after it.
fn end(text: &str, whole: bool) -> Option<usize> {
    let limit = text.char_indices().nth(LONGEST).map(|(at, _)| at);
    let mut marks = text.char_indices().peekable();
    while let Some((at, c)) = marks.next() {
        if limit.is_some_and(|limit| at >= limit) {
            break;
        }
        let after = at + c.len_utf8();
        let next = marks.peek().map(|(_, next)| *next);
        let ends = match c {
            '\n' => !text[..at].trim().is_empty(),
            _ if DENSE.contains(&c) => !next.is_some_and(|next| CLOSING.contains(&next) || DENSE.contains(&next)),
            // Without a space it may be a number, or more of the same: "3.5", "..." or a closing quote.
            _ if is_mark(c) || CLOSING.contains(&c) => {
                let close = text[..after].trim_end_matches(CLOSING);
                if close.ends_with(DENSE) {
                    !next.is_some_and(|next| CLOSING.contains(&next))
                } else if next.is_some_and(char::is_whitespace) {
                    match finishes(close, text[after..].trim_start().chars().next()) {
                        Some(ends) => ends,
                        // That depends on what follows.
                        None if !whole => return None,
                        None => true,
                    }
                } else {
                    false
                }
            }
            _ => false,
        };
        if ends {
            let rest = &text[after..];
            return Some(text.len() - rest.trim_start().len());
        }
    }
    if let Some(limit) = limit {
        // Rather a pause at a comma than silence, and rather between words than inside one.
        let part = &text[..limit];
        let comma = part.match_indices([',', ';', ':', '–', '—', '，', '、']).map(|(at, mark)| at + mark.len());
        let comma =
            comma.filter(|at| *at > limit / 3 && !part[*at..].starts_with(|c: char| c.is_ascii_digit())).next_back();
        let space = part.rfind(char::is_whitespace);
        let cut = comma.or(space).filter(|at| *at > 0).unwrap_or(limit);
        return Some(text.len() - text[cut..].trim_start().len());
    }
    (whole && !text.is_empty()).then_some(text.len())
}

fn is_mark(c: char) -> bool {
    matches!(c, '.' | '!' | '?' | '…' | '।' | '॥' | '؟' | '۔')
}

/// Whether text that is followed by a space and `next` is a whole sentence. `None` if `next` would have to be known.
fn finishes(text: &str, next: Option<char>) -> Option<bool> {
    let Some(before) = text.strip_suffix(is_mark) else { return Some(false) };
    if !text.ends_with('.') {
        return Some(true);
    }
    let word = before.rsplit(|c: char| c.is_whitespace() || c == '(').next().unwrap_or_default();
    // "e.g.", "U.S." and the like can stand at the end, too.
    if word.contains('.') && word.split('.').all(|part| part.chars().count() == 1) {
        return next.map(|next| !next.is_lowercase() && !matches!(word.to_ascii_lowercase().as_str(), "e.g" | "i.e"));
    }
    let short = SHORT.iter().any(|s| word.eq_ignore_ascii_case(s));
    // A single letter is an initial, and a lone number begins an item of a list.
    let initial = word != "I" && word.chars().count() == 1 && word.chars().all(char::is_alphabetic);
    let item = !word.is_empty() && word == before.trim() && word.chars().all(|c| c.is_ascii_digit());
    Some(!(short || initial || item))
}

/// What an engine should read: one line, without the marks that are only meant for the eye.
fn speakable(text: &str) -> String {
    let text = without_addresses(text);
    let mut spoken = String::new();
    let letters: Vec<char> = text.chars().collect();
    for (i, &c) in letters.iter().enumerate() {
        let before = i.checked_sub(1).map(|i| letters[i]);
        let after = letters.get(i + 1).copied();
        let between = |test: fn(char) -> bool| before.is_some_and(test) && after.is_some_and(test);
        match c {
            '#' if after.is_some_and(|c| c.is_ascii_digit()) => spoken.push_str("number "),
            // In a name it separates words, and between numbers these are signs. Elsewhere they are marks.
            '_' if between(char::is_alphanumeric) => spoken.push(' '),
            '*' | '<' | '>' | '|' | '~' if between(char::is_whitespace) && !spoken.trim().is_empty() => spoken.push(c),
            '*' | '_' | '`' | '#' | '~' | '|' | '<' | '>' => {}
            '’' | '‘' => spoken.push('\''),
            '“' | '”' => spoken.push('"'),
            c if c.is_whitespace() || c.is_control() => spoken.push(' '),
            c if is_picture(c) => {}
            c => spoken.push(c),
        }
    }
    spoken.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Arrows, symbols and emoji, with what joins and colours them.
fn is_picture(c: char) -> bool {
    matches!(c, '\u{200d}' | '\u{2190}'..='\u{21ff}' | '\u{2300}'..='\u{2bff}' | '\u{fe00}'..='\u{fe0f}' | '\u{1f000}'..='\u{1faff}' | '\u{e0000}'..)
}

/// Of a link only the words, and of a bare address only the place.
fn without_addresses(text: &str) -> String {
    let mut found = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("](").into_iter().chain(rest.find("://")).min() {
        let address = rest[at..].starts_with("://");
        let (before, after) = (&rest[..at], &rest[at + if address { 3 } else { 2 }..]);
        if address {
            found.push_str(before.trim_end_matches(|c: char| c.is_ascii_alphabetic()));
            let place = after.find(|c: char| c.is_whitespace() || "/?#)>\"".contains(c)).unwrap_or(after.len());
            let all = after.find(|c: char| c.is_whitespace() || ")>\"".contains(c)).unwrap_or(after.len());
            let marks = &after[after[..all].trim_end_matches(['.', ',', '!', '?', ':', ';']).len()..all];
            found.push_str(after[..place].trim_end_matches(['.', ',', '!', '?', ':', ';']));
            found.push_str(marks);
            rest = &after[all..];
        } else {
            match before.rfind('[') {
                Some(open) => {
                    found.push_str(&before[..open]);
                    found.push_str(&before[open + 1..]);
                }
                None => found.push_str(before),
            }
            rest = after.find(')').map_or("", |end| &after[end + 1..]);
        }
    }
    found + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(text: &str) -> Vec<String> {
        Sentences::default().next("l", text, true).into_iter().map(|s| s.text).collect()
    }

    #[test]
    fn a_sentence_is_ready_as_soon_as_the_next_word_can_begin() {
        let mut sentences = Sentences::default();
        assert!(sentences.next("l", "Tom is do", false).is_empty());
        assert!(sentences.next("l", "Tom is done.", false).is_empty());
        let first = sentences.next("l", "Tom is done. The can", false);
        assert_eq!(first, [Sentence { line: "l".into(), from: 0, to: 13, text: "Tom is done.".into() }]);
        let rest = sentences.next("l", "Tom is done. The candles", true);
        assert_eq!(rest, [Sentence { line: "l".into(), from: 13, to: 24, text: "The candles".into() }]);
        assert!(sentences.next("l", "Tom is done. The candles", true).is_empty());
    }

    #[test]
    fn a_text_that_became_shorter_has_nothing_more_to_say() {
        let mut sentences = Sentences::default();
        assert_eq!(sentences.next("l", "Tom is done. Really. A", false).len(), 2);
        assert!(sentences.next("l", "Tom is done.", true).is_empty());
        assert!(sentences.next("l", "Tom is done. Reaé", true).is_empty());
    }

    #[test]
    fn not_every_full_stop_ends_a_sentence() {
        assert_eq!(
            cut("Dr. Lee slept 3.5 hours, e.g. on Friday. J. Doe did not."),
            ["Dr. Lee slept 3.5 hours, e.g. on Friday.", "J. Doe did not."]
        );
        assert_eq!(
            cut("No. I mean it! \"Really?\" Yes… (Well.) Fine"),
            ["No.", "I mean it!", "\"Really?\"", "Yes…", "(Well.)", "Fine"]
        );
        assert_eq!(cut("1. Milk\n2. Eggs"), ["1. Milk", "2. Eggs"]);
    }

    #[test]
    fn marks_for_the_eye_are_not_read_out() {
        assert_eq!(cut("**Look** at `#3` 🎉 – it’s #new.\n\n🎉"), ["Look at number 3 – it's new."]);
    }

    #[test]
    fn what_is_said_means_what_is_written() {
        for (text, spoken) in [
            ("He moved 3. Then 4. Next.", vec!["He moved 3.", "Then 4.", "Next."]),
            ("She lives in the U.S. today. I do not.", vec!["She lives in the U.S. today.", "I do not."]),
            ("She left the U.S. Then she came back.", vec!["She left the U.S.", "Then she came back."]),
            ("**Done.** Next.", vec!["Done.", "Next."]),
            ("你好。世界！", vec!["你好。", "世界！"]),
            ("「はい。」次です！", vec!["「はい。」", "次です！"]),
            ("नमस्ते दुनिया। अगला।", vec!["नमस्ते दुनिया।", "अगला।"]),
            ("Use `foo_bar` and 3 < 4.", vec!["Use foo bar and 3 < 4."]),
            ("See [the docs](https://a.example/get_x). Bye.", vec!["See the docs.", "Bye."]),
            ("It is at https://a.example/get_x?y=1. Bye.", vec!["It is at a.example.", "Bye."]),
            ("* One _small_ thing", vec!["One small thing"]),
            ("👩‍💻 → ok ❤️", vec!["ok"]),
        ] {
            assert_eq!(cut(text), spoken, "{text}");
        }
        // Whether this is the end shows only with the next word.
        assert!(Sentences::default().next("l", "She lives in the U.S. ", false).is_empty());
    }

    #[test]
    fn nothing_is_too_long_to_be_stopped() {
        let words = "and then, one more ".repeat(2000);
        let pieces = Sentences::default().next("l", &words, false);
        assert!(
            pieces.len() > 100 && pieces.iter().all(|s| s.text.chars().count() <= LONGEST && s.text.ends_with("then,"))
        );
        let letters = "ä".repeat(1000);
        assert_eq!(cut(&letters).concat(), letters);
    }

    #[test]
    fn positions_count_like_the_viewport_does() {
        let found = Sentences::default().next("l", "🎉 Yes! Go", true);
        assert_eq!(found.iter().map(|s| (s.from, s.to)).collect::<Vec<_>>(), [(0, 8), (8, 10)]);
    }
}
