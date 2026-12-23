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
                    match finishes(close, &text[after..], whole) {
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
        if ends && c != '\n' {
            match inside(text, after, whole) {
                Some(true) => continue,
                Some(false) => {}
                None if limit.is_none() => return None,
                // This long, code that has no end is probably none, but a link is cut before it and not inside.
                None if text[..after].matches('`').count().is_multiple_of(2) => continue,
                None => {}
            }
        }
        if ends {
            let rest = &text[after..];
            return Some(text.len() - rest.trim_start().len());
        }
    }
    if let Some(limit) = limit {
        // Rather a pause at a comma than silence, and rather between words than inside one.
        let part = &text[..limit];
        let mut commas = part.match_indices([',', ';', ':', '–', '—', '，', '、']).map(|(at, mark)| at + mark.len());
        let comma = commas.rfind(|at| *at > limit / 3 && !part[*at..].starts_with(|c: char| c.is_ascii_digit()));
        let space = part.rfind(char::is_whitespace);
        let cut = comma.or(space).filter(|at| *at > 0).unwrap_or(limit);
        // A word and a colon are a pause or the beginning of an address, and what comes next tells which.
        let scheme = text.trim_end_matches('/').strip_suffix(':').filter(|_| !whole);
        let word = scheme.map(|before| before.trim_end_matches(|c: char| c.is_ascii_alphabetic()).len());
        if word.is_some_and(|word| cut > word) {
            return None;
        }
        // An address is not said, so it does not count, but half of one would be.
        let cut = match address_around(text, cut, whole) {
            Some((open, _)) if !text[..open].trim().is_empty() => open,
            Some((_, Some(close))) => close,
            Some((_, None)) => return None,
            None => cut,
        };
        return Some(text.len() - text[cut..].trim_start().len());
    }
    (whole && !text.is_empty()).then_some(text.len())
}

/// Where the [link](address) or the bare address begins and ends that this place is inside of. No end if that is still to
/// come.
fn address_around(text: &str, at: usize, whole: bool) -> Option<(usize, Option<usize>)> {
    let links = text.match_indices("](").filter_map(|(middle, _)| {
        let from = middle + 2;
        Some((text[..middle].rfind('[')?, address_end(&text[from..]).map(|end| from + end)))
    });
    // Words in such a bracket may turn out to be a link, unless there are too many of them.
    let begun = text.rfind('[').filter(|open| {
        let words = &text[*open..];
        !whole && (words.ends_with(']') || !words.contains(']') && !text[..*open].trim().is_empty())
    });
    let bare = text.match_indices("://").map(|(middle, _)| {
        let from = middle + 3;
        (
            text[..middle].trim_end_matches(|c: char| c.is_ascii_alphabetic()).len(),
            bare_end(&text[from..]).map(|end| from + end),
        )
    });
    let end = |end: Option<usize>| end.or_else(|| whole.then_some(text.len()));
    let all = links.chain(begun.map(|open| (open, None))).chain(bare).map(|(open, to)| (open, end(to)));
    all.filter(|(open, end)| *open < at && end.is_none_or(|end| at < end)).min_by_key(|(open, _)| *open)
}

/// How long an address is that stands in a text by itself, from its place on. `None` if it goes on until the end.
fn bare_end(text: &str) -> Option<usize> {
    let mut open = 0;
    let end = text.char_indices().find(|(_, c)| match c {
        '(' => {
            open += 1;
            false
        }
        ')' => {
            open -= 1;
            open < 0
        }
        c => c.is_whitespace() || matches!(c, '>' | '"'),
    });
    end.map(|(at, _)| at)
}

/// How long the address of a link is, with the bracket that ends it. It can have brackets itself.
fn address_end(text: &str) -> Option<usize> {
    let mut open = 0;
    let line = text.find('\n');
    let end = text[..line.unwrap_or(text.len())].char_indices().find(|(_, c)| {
        match c {
            '(' => open += 1,
            ')' if open == 0 => return true,
            ')' => open -= 1,
            _ => {}
        }
        false
    });
    // With a bracket that is never closed, the first one that closes ends it.
    end.map(|(at, _)| at + 1).or_else(|| line.map(|line| text[..line].find(')').map_or(line, |at| at + 1)))
}

/// Whether a place is in the middle of `code` or of the words of a [link](address), which are never cut in two. `None` if
/// that depends on what follows.
fn inside(text: &str, at: usize, whole: bool) -> Option<bool> {
    let begin = text[..at].rfind('\n').map_or(0, |line| line + 1);
    let (before, rest) = (&text[begin..at], &text[at..]);
    let (rest, over) = rest.split_once('\n').map_or((rest, whole), |(rest, _)| (rest, true));
    if !before.matches('`').count().is_multiple_of(2) {
        return if rest.contains('`') { Some(true) } else { over.then_some(false) };
    }
    let Some(open) = before.rfind('[').filter(|open| !before[*open..].contains(']')) else { return Some(false) };
    if before[..open].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
        return Some(false);
    }
    match rest.split_once(']') {
        Some((_, "")) | None => over.then_some(false),
        Some((_, next)) => Some(next.starts_with('(')),
    }
}

fn is_mark(c: char) -> bool {
    matches!(c, '.' | '!' | '?' | '…' | '।' | '॥' | '؟' | '۔')
}

/// Words that begin a sentence much more often than they are part of a name.
const STARTS: &[&str] = &[
    "a", "after", "all", "also", "an", "and", "are", "as", "at", "but", "can", "do", "for", "from", "he", "here",
    "how", "however", "i", "if", "in", "is", "it", "its", "let", "my", "no", "not", "now", "on", "one", "our",
    "please", "she", "so", "some", "that", "the", "their", "then", "there", "these", "they", "this", "those", "to",
    "we", "what", "when", "where", "which", "who", "why", "with", "yes", "you", "your",
];

/// Whether text is a whole sentence when `rest` follows it after a space. `None` if more of that would have to be known.
fn finishes(text: &str, rest: &str, whole: bool) -> Option<bool> {
    let Some(before) = text.strip_suffix(is_mark) else { return Some(false) };
    if !text.ends_with('.') {
        return Some(true);
    }
    let word = before.rsplit(|c: char| c.is_whitespace() || c == '(').next().unwrap_or_default();
    // "e.g.", "U.S." and the like can stand at the end, too.
    if word.contains('.') && word.split('.').all(|part| part.chars().count() == 1) {
        if matches!(word.to_ascii_lowercase().as_str(), "e.g" | "i.e") {
            return Some(false);
        }
        // "The U.S. Navy" goes on, and "the U.S. The" does not. Not to pause is the smaller mistake.
        let rest = rest.trim_start();
        let next = rest.split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’').next().unwrap_or_default();
        let known = whole || next.len() < rest.len();
        let starts = || STARTS.contains(&next.split(['\'', '’']).next().unwrap_or_default().to_lowercase().as_str());
        return known.then(|| !next.starts_with(char::is_lowercase) && (next.is_empty() || starts()));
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
    // In `code` these brackets mean something.
    let parts: Vec<_> = text.split('`').collect();
    let code = |i: usize| i % 2 == 1 && i + 1 < parts.len();
    let parts = parts.iter().enumerate().map(|(i, part)| if code(i) { (*part).into() } else { without_tags(part) });
    let text = parts.collect::<Vec<_>>().join("`");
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
            // Between spaces and between letters nothing can be marked, so these are signs that mean something.
            '*' | '|' | '~' if between(char::is_whitespace) && !spoken.trim().is_empty() => spoken.push(c),
            '*' | '|' if between(char::is_alphanumeric) => spoken.push(c),
            '~' if after.is_some_and(|c| c.is_ascii_digit()) && before != Some('~') => spoken.push_str("about "),
            // At the beginning of a line it marks a quotation.
            '>' if spoken.trim().is_empty() => {}
            '*' | '_' | '`' | '#' | '~' | '|' => {}
            '’' | '‘' => spoken.push('\''),
            '“' | '”' => spoken.push('"'),
            c if c.is_whitespace() || c.is_control() => spoken.push(' '),
            c if is_picture(c) => {}
            c => spoken.push(c),
        }
    }
    spoken.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The text without the tags of HTML. Everything else between such brackets is a comparison.
fn without_tags(text: &str) -> String {
    const TAGS: &[&str] = &[
        "a",
        "b",
        "blockquote",
        "br",
        "code",
        "details",
        "div",
        "em",
        "h1",
        "h2",
        "h3",
        "hr",
        "i",
        "img",
        "kbd",
        "li",
        "mark",
        "ol",
        "p",
        "pre",
        "s",
        "small",
        "span",
        "strong",
        "sub",
        "summary",
        "sup",
        "table",
        "td",
        "th",
        "tr",
        "u",
        "ul",
    ];
    let (mut found, mut rest) = (String::new(), text);
    while let Some(at) = rest.find('<') {
        let after = &rest[at + 1..];
        let tag = after.find('>').filter(|end| {
            let inside = after[..*end].trim_matches('/').trim_end();
            let (name, more) = inside.split_once(' ').unwrap_or((inside, ""));
            TAGS.contains(&name.to_ascii_lowercase().as_str()) && (more.is_empty() || more.contains("=\""))
        });
        found.push_str(&rest[..at]);
        found.push_str(if tag.is_some() { "" } else { "<" });
        rest = tag.map_or(after, |end| &after[end + 1..]);
    }
    found + rest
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
            let all = bare_end(after).unwrap_or(after.len());
            let marks = &after[after[..all].trim_end_matches(['.', ',', '!', '?', ':', ';']).len()..all];
            found.push_str(after[..place].trim_end_matches(['.', ',', '!', '?', ':', ';']));
            found.push_str(marks);
            rest = &after[all..];
        } else {
            // Directly after a letter it is a place in a list: `f[i](x)`. In `code` nothing is a link.
            let link = |open: &usize| {
                let ahead = found.clone() + &before[..*open];
                !ahead.ends_with(|c: char| c.is_alphanumeric() || c == '_' || c == ')' || c == ']')
                    && ahead.matches('`').count().is_multiple_of(2)
            };
            match before.rfind('[').filter(link) {
                None => {
                    found.push_str(before);
                    found.push_str("](");
                    rest = after;
                    continue;
                }
                Some(open) => {
                    found.push_str(&before[..open]);
                    found.push_str(&before[open + 1..]);
                }
            }
            let end = address_end(after).or_else(|| after.find(')').map(|at| at + 1));
            rest = end.map_or("", |end| &after[end..]);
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
            ("If 3<4, then 2*3 is 6.", vec!["If 3<4, then 2*3 is 6."]),
            ("I used `if (x<=y)`.", vec!["I used if (x<=y)."]),
            ("If a<b and c>d, stop.", vec!["If a<b and c>d, stop."]),
            ("Here x = f[i](foo). Then `g[a](b)`.", vec!["Here x = f[i](foo).", "Then g[a](b)."]),
            ("<b>Bold</b> and <a href=\"x\">a link</a><br/>.", vec!["Bold and a link."]),
            ("> Quoted **words**, ~~old~~ and ~5 more.", vec!["Quoted words, old and about 5 more."]),
            ("Dr. Chen joined the U.S. Navy. She left.", vec!["Dr. Chen joined the U.S. Navy.", "She left."]),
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

    #[test]
    fn no_part_of_an_address_is_said() {
        let long = "x".repeat(340);
        let words = "word ".repeat(80);
        for (text, right) in [
            (format!("Look at [docs](https://example.org/{long}). Here."), "Look at docs Here.".to_owned()),
            (format!("See [the docs](https://example.org/{long}). Here."), "See the docs Here.".into()),
            (
                format!("See [the docs, all of them](https://example.org/{long}). Here."),
                "See the docs, all of them Here.".into(),
            ),
            (format!("[The docs](https://example.org/{long}) here."), "The docs here.".into()),
            (format!("See https://example.org/{long} here."), "See example.org here.".into()),
            (format!("See https://example.org/a_(b)/{long}, or not."), "See example.org, or not.".into()),
            // A bracket with very many words is no link, and is said as it comes.
            (format!("See [{words}] here."), format!("See [{}] here.", words.trim())),
        ] {
            for size in [1, 7, 1000] {
                let mut sentences = Sentences::default();
                let ends = (0..text.len()).step_by(size).skip(1).map(|end| (end, false)).chain([(text.len(), true)]);
                let said: Vec<_> = ends.flat_map(|(end, whole)| sentences.next("l", &text[..end], whole)).collect();
                let said: Vec<_> = said.into_iter().map(|s| s.text).collect();
                // It is too long to wait for its full stop.
                assert_eq!(said.join(" ").replace(" ]", "]"), right, "{size}");
            }
        }
        assert_eq!(
            cut("See https://example.org/path_(more)/rest (or https://example.org/b)."),
            ["See example.org (or example.org)."]
        );
        assert_eq!(cut("See [docs](https://host/path_(more)/rest) now."), ["See docs now."]);
        assert_eq!(cut("See [docs](https://host/path_(more) now."), ["See docs now."]);
        assert_eq!(cut(&format!("[docs](https://host/{long}")), ["docs"]);
    }

    #[test]
    fn no_address_is_said_wherever_it_begins_and_however_it_arrives() {
        let words = "some words that go on and on without any end ".repeat(9);
        for rest in [
            "https://example.org/private/path?x=123 here. Next.",
            "[New York. A travel guide](/private/path?x=123) here. Next.",
            "[New York. A guide, too](https://example.org/private/path) here. Next.",
            "**[New York! A guide](https://example.org/private/path)** here. Next.",
        ] {
            for before in 285..325 {
                let text = format!("{} {rest}", &words[..before]);
                let all = cut(&text).join(" ");
                assert!(!all.contains("private") && all.ends_with("here. Next."), "{all}");
                for step in [1, 3, 7] {
                    let (mut sentences, mut found) = (Sentences::default(), vec![]);
                    for end in (step..text.len()).step_by(step).chain([text.len()]) {
                        found.extend(sentences.next("l", &text[..end], end == text.len()));
                    }
                    let found: Vec<_> = found.into_iter().map(|s| s.text).collect();
                    assert!(found.iter().all(|s| s.chars().count() <= LONGEST), "{found:?}");
                    // An address that got a piece of its own is no less said than before.
                    assert_eq!(found.join(" "), all, "{before} by {step}");
                }
            }
        }
    }

    #[test]
    fn links_and_code_are_not_cut_in_two() {
        for (text, right) in [
            ("Read [New York. A guide](https://example.org/travel). Next.", vec!["Read New York. A guide.", "Next."]),
            ("Use `#include <a>` and `Vec<i>` for now. Next.", vec!["Use include <a> and Vec<i> for now.", "Next."]),
            ("Call `a. b` here. Next.", vec!["Call a. b here.", "Next."]),
            // These only begin like one.
            ("See [this. That", vec!["See [this.", "That"]),
            ("See [this. That] here. Next.", vec!["See [this.", "That] here.", "Next."]),
            ("A lone ` mark. Next.", vec!["A lone mark.", "Next."]),
            ("<b>Bold `x` words</b>. Next.", vec!["Bold x words.", "Next."]),
        ] {
            // However it arrives, what was handed out early is the same.
            for step in [1, 3, text.len()] {
                let (mut sentences, mut found) = (Sentences::default(), vec![]);
                for end in (step..text.len()).step_by(step).chain([text.len()]) {
                    found.extend(sentences.next("l", &text[..end], end == text.len()));
                }
                assert_eq!(found.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), right, "{text} by {step}");
            }
        }
    }
}
