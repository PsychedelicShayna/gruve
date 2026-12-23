//! Cuts text into sentences while it is still being written, so that the voice can start before the end is known.

use super::Sentence;

/// Words whose full stop does not end a sentence.
const SHORT: &[&str] = &["mr", "mrs", "ms", "dr", "st", "vs", "etc", "e.g", "i.e", "approx"];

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
    let mut marks = text.char_indices().peekable();
    while let Some((at, c)) = marks.next() {
        let next = marks.peek().map(|(_, next)| *next);
        let ends = match c {
            '\n' => !text[..at].trim().is_empty(),
            // Without a space it may be a number, or more of the same: "3.5", "..." or a closing quote.
            '.' | '!' | '?' | '…' | '"' | '”' | ')' => {
                next.is_some_and(char::is_whitespace) && finishes(&text[..at + c.len_utf8()])
            }
            _ => false,
        };
        if ends {
            let rest = &text[at + c.len_utf8()..];
            return Some(text.len() - rest.trim_start().len());
        }
    }
    (whole && !text.is_empty()).then_some(text.len())
}

/// Whether this can be a whole sentence: it has an end mark, and that is not the one of a short form.
fn finishes(text: &str) -> bool {
    let bare = text.trim_end_matches(['"', '”', ')']);
    let Some(before) = bare.strip_suffix(['.', '!', '?', '…']) else { return false };
    if !bare.ends_with('.') {
        return true;
    }
    let word = before.rsplit(|c: char| c.is_whitespace() || c == '(').next().unwrap_or_default();
    let short = SHORT.iter().any(|s| word.eq_ignore_ascii_case(s));
    // A single letter is an initial, and a lone number begins an item of a list.
    let initial = word.chars().count() == 1 && word != "I";
    let item = !word.is_empty() && word == before.trim() && word.chars().all(|c| c.is_ascii_digit());
    !(short || initial || item)
}

/// What an engine should read: one line, without the marks that are only meant for the eye.
fn speakable(text: &str) -> String {
    let mut spoken = String::new();
    let mut letters = text.chars().peekable();
    while let Some(c) = letters.next() {
        match c {
            '#' if letters.peek().is_some_and(char::is_ascii_digit) => spoken.push_str("number "),
            '*' | '_' | '`' | '#' | '~' | '|' | '<' | '>' => {}
            '’' | '‘' => spoken.push('\''),
            '“' | '”' => spoken.push('"'),
            c if c.is_whitespace() || c.is_control() => spoken.push(' '),
            c if c.is_alphanumeric() || c.is_ascii() || "–—…°€£¢×÷½¼¾".contains(c) => spoken.push(c),
            _ => {}
        }
    }
    spoken.split_whitespace().collect::<Vec<_>>().join(" ")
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
    fn positions_count_like_the_viewport_does() {
        let found = Sentences::default().next("l", "🎉 Yes! Go", true);
        assert_eq!(found.iter().map(|s| (s.from, s.to)).collect::<Vec<_>>(), [(0, 8), (8, 10)]);
    }
}
