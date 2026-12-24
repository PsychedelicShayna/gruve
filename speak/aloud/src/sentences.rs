//! From the text of an assistant to the sentences that a voice speaks one by one.

/// Longer ones are cut, because the first sound of a sentence would be late.
const LONGEST: usize = 300;
/// A cut leaves at least so many characters before it, if it can.
const SHORTEST_PART: usize = 100;

const CLOSERS: &[char] = &[')', ']', '"', '\'', '”', '’', '»'];

/// A full stop after these ends no sentence.
const ABBREVIATIONS: &[&str] = &[
    "mr", "mrs", "ms", "dr", "prof", "st", "vs", "no", "e.g", "i.e", "approx", "fig",
];

/// The sentences of a text, as they are counted in `voice.sentence`. The same text always has the
/// same ones, so a second voice can go on where the first one failed.
///
/// Signs that only mean something on a screen are left out. Every line ends a sentence, so the
/// points of a list are separate ones.
pub fn split_into_sentences(text: &str) -> Vec<String> {
    let mut is_in_code = false;
    let lines = text.lines().filter_map(|line| {
        if line.trim_start().starts_with("```") {
            is_in_code = !is_in_code;
            return None;
        }
        Some(match is_in_code {
            true => line.split_whitespace().collect::<Vec<_>>().join(" "),
            false => clean_line(line),
        })
    });
    lines
        .flat_map(|line| split_line(&line))
        .flat_map(|sentence| cut_long(&sentence))
        .filter(|sentence| sentence.contains(char::is_alphanumeric))
        .collect()
}

/// Without the signs of Markdown, and with one space between words.
fn clean_line(line: &str) -> String {
    let line = line.trim_start();
    let without_heading = line.trim_start_matches('#');
    let content = if without_heading.starts_with(' ') {
        without_heading
    } else {
        line
    };
    let content = ["- ", "* ", "+ ", "> "]
        .iter()
        .find_map(|sign| content.strip_prefix(sign))
        .unwrap_or(content);

    let signs = leave_out_emphasis(&mark_code(&keep_link_texts(content)));
    let is_space = |it: &Sign| it.sign.is_whitespace() || it.sign.is_control();
    let words: Vec<_> = signs.split(is_space).filter(|it| !it.is_empty()).collect();
    let is_number_at = |place: Option<usize>| {
        let word = place.and_then(|it| words.get(it));
        word.is_some_and(|word| word.iter().any(|it| it.sign.is_ascii_digit()))
    };

    let mut cleaned = String::new();
    for (place, word) in words.iter().enumerate() {
        let is_dash = matches!(
            word,
            [Sign {
                sign: '—' | '–' | '-',
                is_code: false
            }]
        );
        let is_minus = is_number_at(place.checked_sub(1)) && is_number_at(Some(place + 1));
        if is_dash && !is_minus {
            // A voice makes its pause at a comma.
            cleaned.push(',');
            continue;
        }
        if !cleaned.is_empty() {
            cleaned.push(' ');
        }
        cleaned.extend(word.iter().map(|it| it.sign));
    }
    cleaned
}

#[derive(Clone, Copy)]
struct Sign {
    sign: char,
    /// It stands between backticks, so it means itself.
    is_code: bool,
}

/// Leaves out the backticks.
fn mark_code(line: &str) -> Vec<Sign> {
    let mut signs = Vec::new();
    let mut parts = line.split('`').peekable();
    let mut is_code = false;
    while let Some(part) = parts.next() {
        // The last part has no backtick behind it.
        let is_closed = parts.peek().is_some();
        let is_code_here = is_code && is_closed;
        signs.extend(part.chars().map(|sign| Sign {
            sign,
            is_code: is_code_here,
        }));
        is_code = !is_code;
    }
    signs
}

/// Leaves out the stars around words. All others stay, as in "2*3".
fn leave_out_emphasis(signs: &[Sign]) -> Vec<Sign> {
    let is_star = |it: &Sign| it.sign == '*' && !it.is_code;
    let mut is_left_out = vec![false; signs.len()];
    // Where stars begin that can still be closed.
    let mut open: Vec<usize> = Vec::new();

    for at in (0..signs.len()).filter(|at| is_star(&signs[*at])) {
        let mut before = signs[..at].iter().rev().skip_while(|it| is_star(it));
        let mut after = signs[at..].iter().skip_while(|it| is_star(it));
        let is_behind_word = before.next().is_some_and(|it| !it.sign.is_whitespace());
        let is_before_word = after.next().is_some_and(|it| !it.sign.is_whitespace());
        let is_inside_word = is_behind_word && is_before_word && {
            let before = signs[..at].iter().rev().find(|it| !is_star(it));
            before.is_some_and(|it| it.sign.is_alphanumeric())
        };
        if let Some(begin) = open.pop_if(|_| is_behind_word) {
            is_left_out[begin] = true;
            is_left_out[at] = true;
        } else if is_before_word && !is_inside_word {
            open.push(at);
        }
    }

    let kept = signs.iter().zip(is_left_out);
    kept.filter(|(_, is_left_out)| !is_left_out)
        .map(|(it, _)| *it)
        .collect()
}

/// Of `[text](address)`, only the text is read. The address can have brackets in pairs.
fn keep_link_texts(line: &str) -> String {
    let mut kept = String::new();
    let mut rest = line;
    while let Some(middle) = rest.find("](") {
        let (before, after) = rest.split_at(middle);
        let (Some(begin), Some(end)) = (before.rfind('['), find_closing(&after[1..])) else {
            break;
        };
        kept.push_str(&before[..begin]);
        kept.push_str(&before[begin + 1..]);
        rest = &after[1 + end + 1..];
    }
    kept.push_str(rest);
    kept
}

/// The bracket that closes the first one.
fn find_closing(text: &str) -> Option<usize> {
    let mut depth = 0;
    let mut places = text.char_indices().filter(|(_, it)| "()".contains(*it));
    places.find_map(|(place, sign)| {
        depth += if sign == '(' { 1 } else { -1 };
        (depth == 0).then_some(place)
    })
}

fn split_line(line: &str) -> Vec<String> {
    let mut sentences = Vec::new();
    let mut sentence: Vec<&str> = Vec::new();
    let mut words = line.split(' ').peekable();

    while let Some(word) = words.next() {
        let is_first = sentence.is_empty();
        sentence.push(word);
        if ends_sentence(word, is_first, words.peek().copied()) {
            sentences.push(sentence.join(" "));
            sentence.clear();
        }
    }
    sentences.push(sentence.join(" "));
    sentences
}

fn ends_sentence(word: &str, is_first: bool, next: Option<&str>) -> bool {
    let bare = word.trim_end_matches(CLOSERS);
    if bare.ends_with(['!', '?', '…']) {
        return true;
    }
    let Some(before) = bare.strip_suffix('.') else {
        return false;
    };

    let goes_on = next.is_some_and(|it| it.starts_with(char::is_lowercase));
    let before = before.trim_start_matches(|it: char| !it.is_alphanumeric());
    let is_abbreviation = ABBREVIATIONS.contains(&before.to_lowercase().as_str());
    let is_initial = before.chars().count() == 1 && before != "I" && !is_number(before);
    // The "1." of a list.
    let is_label = is_first && is_number(before);
    !(goes_on || is_abbreviation || is_initial || is_label)
}

fn is_number(word: &str) -> bool {
    !word.is_empty() && word.chars().all(|it| it.is_ascii_digit())
}

/// Cuts after a comma or the like, or else between two words, or else anywhere.
fn cut_long(sentence: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut rest: Vec<char> = sentence.chars().collect();
    while rest.len() > LONGEST {
        let places = SHORTEST_PART..LONGEST;
        let is_pause = |at: &usize| matches!(rest[at - 1], ',' | ';' | ':') && rest[*at] == ' ';
        let is_space = |at: &usize| rest[*at] == ' ';
        let place = places.clone().rfind(is_pause);
        let place = place.or(places.clone().rfind(is_space));
        let after = rest.split_off(place.unwrap_or(LONGEST));
        parts.push(rest.iter().collect());
        rest = after.into_iter().skip_while(|it| *it == ' ').collect();
    }
    parts.push(rest.iter().collect());
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_split_where_a_sentence_ends() {
        let cases: &[(&str, &[&str])] = &[
            ("Yes. It is done!", &["Yes.", "It is done!"]),
            ("Really? \"Yes.\" Good", &["Really?", "\"Yes.\"", "Good"]),
            ("Version 1.5 is out.", &["Version 1.5 is out."]),
            ("See main.rs for that.", &["See main.rs for that."]),
            ("Ask Dr. Jones. He knows.", &["Ask Dr. Jones.", "He knows."]),
            (
                "Mail J. Smith (e.g. today).",
                &["Mail J. Smith (e.g. today)."],
            ),
            ("So do I. Good.", &["So do I.", "Good."]),
            ("There are 5. Take 3.", &["There are 5.", "Take 3."]),
            ("Wait ... then go.", &["Wait ... then go."]),
            ("", &[]),
            (" \n\n ", &[]),
            ("— 🙂 ...", &[]),
        ];
        for (text, sentences) in cases {
            assert_eq!(split_into_sentences(text), *sentences, "{text:?}");
        }
    }

    #[test]
    fn signs_for_a_screen_are_not_read() {
        let text = "## The *plan*\n\n- Open `main.rs`\n- Read [the guide](https://example.org/a)\n1. Go\n> C# — not C";
        let sentences = [
            "The plan",
            "Open main.rs",
            "Read the guide",
            "1. Go",
            "C#, not C",
        ];
        assert_eq!(split_into_sentences(text), sentences);
        assert_eq!(split_into_sentences("#1 of [3"), ["#1 of [3"]);
        assert_eq!(split_into_sentences("a](b"), ["a](b"]);
    }

    #[test]
    fn signs_that_mean_something_stay() {
        let cases = [
            ("Run `2*3` and `5 - 2`.", "Run 2*3 and 5 - 2."),
            ("Use `SELECT * FROM users`.", "Use SELECT * FROM users."),
            (
                "So 2*3*4 is 24, and 5 - 2 is 3.",
                "So 2*3*4 is 24, and 5 - 2 is 3.",
            ),
            ("So 2 * 3 is *six*.", "So 2 * 3 is six."),
            (
                "**Note:** the ***best* one** is *a*, **b**",
                "Note: the best one is a, b",
            ),
            ("Pass *args and `**kwargs`", "Pass *args and **kwargs"),
            ("It costs $5 — or `x - y`", "It costs $5, or x - y"),
            ("One ` alone", "One alone"),
            (
                "See [guide](https://example.org/a_(b)/extra?x=1) now",
                "See guide now",
            ),
            ("[`main.rs`](main.rs) is *new*", "main.rs is new"),
        ];
        for (text, sentence) in cases {
            assert_eq!(split_into_sentences(text), [sentence], "{text:?}");
        }
        let code = "Do this:\n```sh\n# a * b\n- x\n```\n*Done*";
        assert_eq!(
            split_into_sentences(code),
            ["Do this:", "# a * b", "- x", "Done"]
        );
    }

    #[test]
    fn a_long_sentence_is_cut_where_it_is_heard_least() {
        let clause = "it goes on and says little, ".repeat(20);
        let parts = split_into_sentences(&clause);
        assert!(parts.iter().all(|it| it.chars().count() <= LONGEST));
        assert!(parts.iter().all(|it| it.ends_with("little,")), "{parts:?}");
        assert_eq!(parts.join(" "), clause.trim());

        let words = "word ".repeat(100);
        let parts = split_into_sentences(&words);
        assert_eq!(parts.join(" "), words.trim());

        let parts = split_into_sentences(&"ä".repeat(700));
        let lengths: Vec<_> = parts.iter().map(|it| it.chars().count()).collect();
        assert_eq!(lengths, [300, 300, 100]);
    }
}
