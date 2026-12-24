//! From the text of an assistant to the sentences that a voice speaks one by one.

use std::ops::Range;

/// Longer ones are cut, because the first sound of a sentence would be late.
const LONGEST: usize = 300;
/// A cut leaves at least so many characters before it, if it can.
const SHORTEST_PART: usize = 100;

/// So many stars are looked at to tell an emphasis from a calculation.
const MOST_STARS_AHEAD: usize = 100;

const CLOSERS: &[char] = &[')', ']', '"', '\'', '”', '’', '»'];

/// A full stop after these ends no sentence.
const ABBREVIATIONS: &[&str] = &[
    "mr", "mrs", "ms", "dr", "prof", "st", "vs", "e.g", "i.e", "approx", "fig",
];

/// The sentences of a text, as they are counted in `voice.sentence`. The same text always has the
/// same ones, so a second voice can go on where the first one failed.
///
/// Signs that only mean something on a screen are left out. Every line ends a sentence, so the
/// points of a list are separate ones.
pub fn split_into_sentences(text: &str) -> Vec<String> {
    // The fence that began it.
    let mut code: Option<Fence> = None;
    let lines = text.lines().filter_map(|line| {
        let fence = find_fence(line);
        let Some(begun) = &code else {
            code = fence;
            return code.is_none().then(|| clean_line(line));
        };
        if fence.is_some_and(|it| it.closes(begun)) {
            code = None;
            return None;
        }
        Some(line.split_whitespace().collect::<Vec<_>>().join(" "))
    });
    lines
        .flat_map(|line| split_line(&line))
        .flat_map(|sentence| cut_long(&sentence))
        .filter(|sentence| sentence.contains(char::is_alphanumeric))
        .collect()
}

/// A line such as "```sh" or "~~~".
struct Fence {
    sign: char,
    length: usize,
    /// As the "sh" in "```sh".
    has_name: bool,
}

impl Fence {
    /// A shorter one, or one with a name, belongs to the code. It can be about Markdown itself.
    fn closes(&self, begun: &Fence) -> bool {
        self.sign == begun.sign && self.length >= begun.length && !self.has_name
    }
}

/// With more of these signs behind it, it is no fence but code in the middle of a line.
fn find_fence(line: &str) -> Option<Fence> {
    let line = line.trim();
    let sign = line.chars().next().filter(|it| matches!(it, '`' | '~'))?;
    let after = line.trim_start_matches(sign);
    let length = line.len() - after.len();
    (length >= 3 && !after.contains(sign)).then_some(Fence {
        sign,
        length,
        has_name: !after.is_empty(),
    })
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

    // An address goes on up to the next space, so the marks behind it have to be found first.
    let signs = leave_out_crossed_out(&keep_link_texts(&mark_code(content)));
    let signs = leave_out_emphasis(&shorten_addresses(&signs), '*');
    let signs = leave_out_emphasis(&signs, '_');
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
                is_literal: false,
                ..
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
    /// It stands between backticks or behind a backslash, so it means itself.
    is_literal: bool,
    /// The number of the code that it is a part of. 0 is none.
    code: usize,
    /// A link began or ended behind it, or something was left out. So no address goes on there.
    is_last: bool,
}

impl Sign {
    fn is(&self, sign: char) -> bool {
        self.sign == sign && !self.is_literal
    }
}

/// Leaves out the backticks, and the backslashes that take the meaning from the next sign.
fn mark_code(line: &str) -> Vec<Sign> {
    let mut signs = Vec::new();
    let mut rest = line;
    let mut count = 0;
    while let Some(first) = rest.chars().next() {
        let behind = &rest[first.len_utf8()..];
        if first == '`' {
            let after = rest.trim_start_matches('`');
            let ticks = &rest[..rest.len() - after.len()];
            // Without the same number of them behind it, it is no code.
            let (code, after) = split_at_ticks(after, ticks).unwrap_or(("", after));
            count += 1;
            signs.extend(code.chars().map(|sign| Sign {
                sign,
                is_literal: true,
                code: count,
                is_last: false,
            }));
            rest = after;
            continue;
        }
        let escaped = behind.chars().next().filter(char::is_ascii_punctuation);
        let escaped = escaped.filter(|_| first == '\\');
        let sign = escaped.unwrap_or(first);
        signs.push(Sign {
            sign,
            is_literal: escaped.is_some(),
            code: 0,
            is_last: false,
        });
        rest = &behind[escaped.map_or(0, char::len_utf8)..];
    }
    signs
}

/// What stands before exactly these backticks, and behind them.
fn split_at_ticks<'a>(text: &'a str, ticks: &str) -> Option<(&'a str, &'a str)> {
    let mut begin = 0;
    loop {
        let place = begin + text[begin..].find('`')?;
        let after = text[place..].trim_start_matches('`');
        begin = text.len() - after.len();
        if begin - place == ticks.len() {
            return Some((&text[..place], after));
        }
    }
}

/// Stars or underscores next to each other.
struct Stars {
    places: Range<usize>,
    is_behind_word: bool,
    is_before_word: bool,
    /// They stand between two things like the sign of a calculation, as in "2*3", "2*-3" or
    /// "a*(b + c)".
    is_between: bool,
    /// As in "2*3", which can be nothing but a calculation.
    is_between_numbers: bool,
}

/// `mark` is a star or an underscore. The latter is a part of any word that goes on around it, as in
/// "snake_case".
fn list_stars(signs: &[Sign], mark: char) -> Vec<Stars> {
    let is_star = mark == '*';
    let is_in_address = find_addresses(signs);
    let mut all = Vec::new();
    // Such a mark has begun something in the path of the address.
    let mut is_path_open = false;
    let mut at = 0;
    while at < signs.len() {
        let count = signs[at..].iter().take_while(|it| it.is(mark)).count();
        if count == 0 {
            at += 1;
            continue;
        }
        // At either end of the line there might as well be a space.
        let before = at.checked_sub(1).map_or(' ', |it| signs[it].sign);
        let after = signs.get(at + count).map_or(' ', |it| it.sign);
        let ends_something = before.is_alphanumeric() || matches!(before, ')' | ']' | '%');
        let is_letter_before = before.is_alphanumeric() && !is_edge(signs, at);
        let is_letter_after = after.is_alphanumeric() && !is_edge(signs, at + count);
        // A path has its own ones, as in "/_a_/b". Only the one that ends a phrase counts. In doubt it
        // is of the path if the address ends there anyway, because then no word is lost with it.
        is_path_open &= is_in_address[at];
        let is_of_path = is_in_address[at]
            && (goes_on(&signs[at + count..]) || is_path_open && ends_address(after));
        is_path_open |= is_in_address[at] && !is_letter_before && !after.is_whitespace();
        let may_end = !is_letter_after && !is_of_path;
        let may_begin = !is_letter_before && !is_in_address[at];
        all.push(Stars {
            places: at..at + count,
            is_behind_word: !before.is_whitespace() && (is_star || may_end),
            is_before_word: !after.is_whitespace() && (is_star || may_begin),
            is_between: is_star && ends_something && begins_value(&signs[at + count..]),
            is_between_numbers: before.is_ascii_digit() && after.is_ascii_digit(),
        });
        at += count;
    }
    all
}

/// Whether code or a link began or ended before this sign, though nothing shows that any more. No word
/// goes on there.
fn is_edge(signs: &[Sign], at: usize) -> bool {
    let before = at.checked_sub(1).and_then(|it| signs.get(it));
    let sides = before.zip(signs.get(at));
    sides.is_some_and(|(before, after)| before.is_last || before.code != after.code)
}

/// Also with a sign before it, as in "-3", "$5" or "-.5".
fn begins_value(signs: &[Sign]) -> bool {
    let is_prefix = |it: &Sign| matches!(it.sign, '-' | '−' | '+' | '$' | '€' | '£');
    let prefixes = signs.iter().take(2).take_while(|it| is_prefix(it)).count();
    let mut value = signs[prefixes..].iter().map(|it| it.sign);
    value.next().is_some_and(|first| {
        first.is_alphanumeric()
            || matches!(first, '(' | '[')
            || (first == '.' && value.next().is_some_and(|it| it.is_ascii_digit()))
    })
}

/// How many stars close something that was opened before all of these.
fn count_next_closing(later: &[Stars]) -> usize {
    let mut open = 0;
    let near = later.iter().take(MOST_STARS_AHEAD);
    for stars in near.filter(|it| !it.is_between) {
        let count = stars.places.len();
        if !stars.is_behind_word {
            open += usize::from(stars.is_before_word) * count;
        } else if count > open {
            return count - open;
        } else {
            open -= count;
        }
    }
    0
}

/// Leaves out these marks around words. All others stay, as in "2*3".
fn leave_out_emphasis(signs: &[Sign], mark: char) -> Vec<Sign> {
    let partners = pair_emphasis(signs, mark);
    let kept = signs.iter().zip(partners);
    kept.filter(|(_, partner)| partner.is_none())
        .map(|(it, _)| *it)
        .collect()
}

/// For every one of these marks around words, a place of the marks at the other end.
fn pair_emphasis(signs: &[Sign], mark: char) -> Vec<Option<usize>> {
    let all = list_stars(signs, mark);
    let mut partners = vec![None; signs.len()];
    // Those that can still be closed.
    let mut open: Vec<Range<usize>> = Vec::new();

    for (index, stars) in all.iter().enumerate() {
        let mut places = stars.places.clone();
        if stars.is_behind_word && !stars.is_between {
            // One that nothing closes, as in "**5 *-3 = -15**", stays.
            let near = open.iter().rev().take(MOST_STARS_AHEAD);
            let unclosed = near.map(Range::len).position(|it| it == places.len());
            open.truncate(open.len() - unclosed.unwrap_or(0));
        }
        let may_close = stars.is_behind_word && !stars.is_between_numbers;
        let closes = open.last().filter(|_| may_close).is_some_and(|it| {
            // It is a calculation if all that is open is closed behind it, as in "**2* -3**".
            let closing = || count_next_closing(&all[index + 1..]);
            match it.len().checked_sub(places.len()) {
                // As in "***un**believable*".
                Some(rest @ 1..) => (1..=rest).contains(&closing()),
                // As in "**un**believable".
                _ if stars.is_between => it.len() == places.len() && closing() != it.len(),
                _ => true,
            }
        });

        while closes && !places.is_empty() {
            let Some(mut opened) = open.pop() else {
                break;
            };
            let count = opened.len().min(places.len());
            partners[opened.end - count..opened.end].fill(Some(places.start));
            partners[places.start..places.start + count].fill(Some(opened.start));
            opened.end -= count;
            places.start += count;
            if !opened.is_empty() {
                open.push(opened);
            }
        }
        if stars.is_before_word && !stars.is_between && !places.is_empty() {
            open.push(places);
        }
    }

    partners
}

/// Leaves out what is crossed out, as in "~~this~~". Read aloud, it would say the opposite.
fn leave_out_crossed_out(signs: &[Sign]) -> Vec<Sign> {
    let is_space = |at: Option<usize>| {
        let sign = at.and_then(|it| signs.get(it));
        sign.is_none_or(|it| it.sign.is_whitespace())
    };
    let mut kept: Vec<Sign> = Vec::new();
    // Where it begins in what is kept.
    let mut begin = None;
    let mut at = 0;
    while at < signs.len() {
        let count = signs[at..].iter().take_while(|it| it.is('~')).count();
        let end = at + count.max(1);
        match begin {
            Some(begun) if count == 2 && !is_space(at.checked_sub(1)) => {
                kept.truncate(begun);
                end_address(&mut kept);
                begin = None;
            }
            _ => {
                if count == 2 && !is_space(Some(end)) {
                    begin = Some(kept.len());
                }
                kept.extend(&signs[at..end]);
            }
        }
        at = end;
    }
    kept
}

/// Of a bare address, only the name of the place is read: "example.org" for
/// `https://www.example.org/a?b=1`. In code as well, because nobody can follow the rest.
fn shorten_addresses(signs: &[Sign]) -> Vec<Sign> {
    let pairs = [
        pair_emphasis(signs, '_'),
        pair_emphasis(signs, '~'),
        pair_quotes(signs),
    ];
    let mut kept: Vec<Sign> = Vec::new();
    let mut at = 0;
    while at < signs.len() {
        let before = kept.last().map_or(' ', |it| it.sign);
        let address = match before.is_alphanumeric() {
            true => None,
            false => begin_address(&signs[at..]),
        };
        // What began before the address and ends in it, ends it.
        let is_end = |place: usize| {
            let mut begins = pairs.iter().filter_map(|it| it[at + place]);
            begins.any(|it| it < at)
        };
        let address = address.map(|begin| (begin, cut_address(&signs[at..], is_end)));
        let Some((begin, address)) = address.filter(|(_, it)| !it.is_empty()) else {
            kept.push(signs[at]);
            at += 1;
            continue;
        };
        at += address.len();
        let place = find_place(address.get(begin..).unwrap_or(&[]));
        if place.is_empty() {
            kept.extend(address);
            continue;
        }
        if before == '<' && signs.get(at).is_some_and(|it| it.is('>')) {
            kept.pop();
            at += 1;
        }
        kept.extend(place);
        if signs.get(at).is_some_and(|it| it.sign.is_alphanumeric()) {
            // The text of a link can stand right behind it.
            kept.push(Sign {
                sign: ' ',
                is_literal: false,
                code: 0,
                is_last: true,
            });
        }
    }
    kept
}

fn ends_address(sign: char) -> bool {
    sign.is_whitespace() || ")]}*\"".contains(sign)
}

/// Whether an address goes on with these signs, as in "a_b", "_a_/b" or "_a_.html".
fn goes_on(signs: &[Sign]) -> bool {
    let mut signs = signs.iter().map(|it| it.sign);
    let first = signs.next().unwrap_or(' ');
    let second = signs.next().unwrap_or(' ');
    let mut near = signs.take(LONGEST).take_while(|it| !it.is_whitespace());
    match first {
        '/' => !second.is_whitespace(),
        '.' | '?' | '=' | '&' | '#' | '%' => second.is_alphanumeric(),
        // One that ends behind a space is of the text.
        '(' => second.is_alphanumeric() && near.any(|it| it == ')'),
        _ => first.is_alphanumeric(),
    }
}

/// Which signs can belong to an address.
fn find_addresses(signs: &[Sign]) -> Vec<bool> {
    let mut end = 0;
    let mut all = Vec::new();
    for at in 0..signs.len() {
        let is_in_word = at > 0 && signs[at - 1].sign.is_alphanumeric();
        if at >= end && !is_in_word && begin_address(&signs[at..]).is_some() {
            end = at + cut_address(&signs[at..], |_| false).len();
        }
        all.push(at < end);
    }
    all
}

/// The length of the "https://" or the like, if there is an address.
fn begin_address(signs: &[Sign]) -> Option<usize> {
    let begins_with = |begin: &&str| {
        let mut wanted = begin.chars().zip(signs);
        signs.len() > begin.len() && wanted.all(|(it, sign)| sign.sign.eq_ignore_ascii_case(&it))
    };
    let mut begins = ["https://", "http://", "www."].iter();
    begins.find(|it| begins_with(it)).map(|it| it.len())
}

/// The address at the beginning, without the signs behind it that belong to the sentence.
fn cut_address(signs: &[Sign], is_end: impl Fn(usize) -> bool) -> &[Sign] {
    // The brackets that were opened in it.
    let mut open = Vec::new();
    let mut ends_before = |at: usize| {
        let Sign { sign, code, .. } = signs[at];
        // A dash or a quotation mark of a text, but not a letter as in "Käse".
        let is_of_text = !sign.is_ascii() && !sign.is_alphanumeric();
        let is_outside = at > 0 && signs[at - 1].is_last || code != signs[0].code;
        let closes_other = match sign {
            '(' | '[' | '{' => {
                open.push(sign);
                false
            }
            ')' => open.pop() != Some('('),
            ']' => open.pop() != Some('['),
            '}' => open.pop() != Some('{'),
            _ => false,
        };
        let is_other = is_of_text || sign.is_whitespace() || "<>\"`*|".contains(sign);
        is_other || is_outside || is_end(at) || closes_other
    };
    let length = (0..signs.len()).find(|at| ends_before(*at));
    let address = &signs[..length.unwrap_or(signs.len())];
    let last = address.iter().rposition(|it| !".,;:!?'".contains(it.sign));
    &address[..last.map_or(0, |it| it + 1)]
}

/// For every single quotation mark that ends something, the place of the one that began it.
fn pair_quotes(signs: &[Sign]) -> Vec<Option<usize>> {
    let is_in_address = find_addresses(signs);
    let mut begins = vec![None; signs.len()];
    let mut open = None;
    for (at, _) in signs.iter().enumerate().filter(|(_, it)| it.sign == '\'') {
        let is_letter = |at: usize| signs.get(at).is_some_and(|it| it.sign.is_alphanumeric());
        let is_space = |at: usize| signs.get(at).is_none_or(|it| it.sign.is_whitespace());
        // One between two letters is an apostrophe, as in "don't".
        let is_behind_letter = at > 0 && is_letter(at - 1) && !is_edge(signs, at);
        let is_before_letter = is_letter(at + 1) && !is_edge(signs, at + 1);
        if open.is_some() {
            let is_of_address = is_in_address[at] && goes_on(&signs[at + 1..]);
            if !is_before_letter && !is_space(at - 1) && !is_of_address {
                begins[at] = open.take();
            }
        } else if !is_behind_letter && !is_space(at + 1) && !is_in_address[at] {
            open = Some(at);
        }
    }
    begins
}

/// The name of the place in an address without its "https://".
fn find_place(address: &[Sign]) -> &[Sign] {
    let mut parts = address.split(|it| "/?#".contains(it.sign));
    let place = parts.next().unwrap_or_default();
    // A name or a password can stand before it.
    let account = place.iter().rposition(|it| it.sign == '@');
    let place = &place[account.map_or(0, |it| it + 1)..];
    let is_www = place.iter().map(|it| it.sign).take(4).eq("www.".chars());
    &place[if is_www { 4 } else { 0 }..]
}

/// Of `[text](address)`, only the text is read. The address can have brackets in pairs.
fn keep_link_texts(signs: &[Sign]) -> Vec<Sign> {
    let ends = list_closing(signs);
    let mut kept: Vec<Sign> = Vec::new();
    // Where a link may have begun in what is kept.
    let mut begins = Vec::new();
    let mut at = 0;
    while at < signs.len() {
        let is_middle = signs[at].is(']') && signs.get(at + 1).is_some_and(|it| it.is('('));
        let begin = begins.last().filter(|_| is_middle).copied();
        let end = begin.and_then(|_| ends[at + 1]);
        if let (Some(begin), Some(end)) = (begin, end) {
            begins.pop();
            kept.remove(begin);
            end_address(&mut kept[..begin]);
            end_address(&mut kept);
            at = end + 1;
            continue;
        }
        if signs[at].is('[') {
            begins.push(kept.len());
        }
        kept.push(signs[at]);
        at += 1;
    }
    kept
}

/// No address goes on behind these.
fn end_address(signs: &mut [Sign]) {
    if let Some(last) = signs.last_mut() {
        last.is_last = true;
    }
}

/// For every round bracket, the place of the one that closes it.
fn list_closing(signs: &[Sign]) -> Vec<Option<usize>> {
    let mut ends = vec![None; signs.len()];
    let mut open = Vec::new();
    for (at, sign) in signs.iter().enumerate() {
        if sign.is('(') {
            open.push(at);
        } else if sign.is(')')
            && let Some(begin) = open.pop()
        {
            ends[begin] = Some(at);
        }
    }
    ends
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
    let before_lower = before.to_lowercase();
    let is_before_number = next.is_some_and(|it| it.starts_with(|it: char| it.is_ascii_digit()));
    let is_abbreviation =
        ABBREVIATIONS.contains(&before_lower.as_str()) || before_lower == "no" && is_before_number;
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
    let signs: Vec<char> = sentence.chars().collect();
    let mut rest = &signs[..];
    while rest.len() > LONGEST {
        let places = SHORTEST_PART..LONGEST;
        let is_pause = |at: &usize| matches!(rest[at - 1], ',' | ';' | ':') && rest[*at] == ' ';
        let is_space = |at: &usize| rest[*at] == ' ';
        let place = places.clone().rfind(is_pause);
        let place = place.or(places.clone().rfind(is_space));
        let (part, after) = rest.split_at(place.unwrap_or(LONGEST));
        parts.push(part.iter().collect());
        rest = after;
        while let [' ', others @ ..] = rest {
            rest = others;
        }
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
            (
                "Is it there? No. It is gone.",
                &["Is it there?", "No.", "It is gone."],
            ),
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
            ("Use ``a ` b`` or `c`", "Use a ` b or c"),
            ("Compute **12*15** first.", "Compute 12*15 first."),
            ("So *a*b* and **a*(b + c)*d**!", "So a*b and a*(b + c)*d!"),
            (
                "It is *un*believable, **so**me say",
                "It is unbelievable, some say",
            ),
            ("The change is **3*-2 = -6**.", "The change is 3*-2 = -6."),
            ("Is *3*-2 = -6* or *a*-b*?", "Is 3*-2 = -6 or a*-b?"),
            ("Take **0.5*.25** or `1`*-.5", "Take 0.5*.25 or 1*-.5"),
            ("Pay **3*$5** or **50%*8**", "Pay 3*$5 or 50%*8"),
            ("In **10**-15 minutes, *5*.", "In 10-15 minutes, 5."),
            (
                "A ***well**-known* **un**do and ***one* two**",
                "A well-known undo and one two",
            ),
            ("Is 2**3 or *2*3* 5 \\* 3?", "Is 2**3 or 2*3 5 * 3?"),
            ("In C:\\temp *and* here", "In C:\\temp and here"),
            ("Call `callbacks[0](value)`.", "Call callbacks[0](value)."),
            (
                "[The `a[0](b)` call](x.md), and [so](y)",
                "The a[0](b) call, and so",
            ),
            (
                "See [guide](https://example.org/a_(b)/extra?x=1) now",
                "See guide now",
            ),
            ("[`main.rs`](main.rs) is *new*", "main.rs is new"),
            ("The result is **3* -2**.", "The result is 3* -2."),
            (
                "It is _very_ important, __so__ (_really_) use snake_case or _x",
                "It is very important, so (really) use snake_case or _x",
            ),
            (
                "**_Both_** and _**both**_ of `__init__`",
                "Both and both of __init__",
            ),
            (
                "It is ~~not~~ so, in ~/a or ~5 ~~ 6",
                "It is so, in ~/a or ~5 ~~ 6",
            ),
            ("```foo``` is *good*.", "foo is good."),
            ("The sum is **5 *-3 = -15**.", "The sum is 5 *-3 = -15."),
            (
                "~~Click at https://example.org/preview~~ Wait for it.",
                "Wait for it.",
            ),
            ("Take No. 5 or no. 6.", "Take No. 5 or no. 6."),
        ];
        for (text, sentence) in cases {
            assert_eq!(split_into_sentences(text), [sentence], "{text:?}");
        }
        let code = "~~~python\n__name__ ~~a~~\n```\n~~~\n__b__";
        assert_eq!(split_into_sentences(code), ["__name__ ~~a~~", "b"]);
        let code = "~~~~markdown\n~~~\nKeep ~~this~~.\n~~~\n~~~~ sh\n~~~~~ \n~~a~~ b";
        assert_eq!(
            split_into_sentences(code),
            ["Keep ~~this~~.", "~~~~ sh", "b"]
        );
        let code = "Do this:\n```sh\n# a * b\n- x\n```\n*Done*";
        assert_eq!(
            split_into_sentences(code),
            ["Do this:", "# a * b", "- x", "Done"]
        );
    }

    #[test]
    fn of_an_address_only_the_place_is_read() {
        let cases = [
            (
                "See https://example.org/docs/a/b?x=1&y=2 for more.",
                "See example.org for more.",
            ),
            ("See <https://www.example.org/a>.", "See example.org."),
            (
                "Open http://localhost:3000/_a_, *now*",
                "Open localhost:3000, now",
            ),
            ("(HTTPS://example.org/a_(b))", "(example.org)"),
            (
                "(www.example.org), **https://example.org/a**!",
                "(example.org), example.org!",
            ),
            (
                "Run `curl https://example.org/a?b`.",
                "Run curl example.org.",
            ),
            (
                "[https://example.org/a](https://example.org/a)",
                "example.org",
            ),
            ("It is _https://example.org/a_ now", "It is example.org now"),
            (
                "Open `https://example.org/a`—never click.",
                "Open example.org—never click.",
            ),
            (
                "See https://example.org/Käse/a—don't click “https://example.org/b”.",
                "See example.org—don't click “example.org”.",
            ),
            ("Not https://name:secret@example.org/a", "Not example.org"),
            (
                "Open (https://example.org/a_(b))--never click.",
                "Open (example.org)--never click.",
            ),
            (
                "Open [https://example.org/a](https://example.org/a)--never click.",
                "Open example.org--never click.",
            ),
            (
                "Open https://example.org/[never](https://example.org/a) here",
                "Open example.org never here",
            ),
            (
                "Open _https://example.org/a_b_--never [https://example.org/a]--click.",
                "Open example.org--never [example.org]--click.",
            ),
            (
                "_Review https://example.org/a_b_--don't, __see https://example.org/_a__--click.",
                "Review example.org--don't, see example.org--click.",
            ),
            (
                "Review _https://example.org/_a_/_b.html_--don't, or _see https://example.org/?q=_a_--no",
                "Review example.org--don't, or see example.org--no",
            ),
            (
                "See https://example.org/_a.html, then https://example.org/__init__.py and a_b_c",
                "See example.org, then example.org and a_b_c",
            ),
            (
                "Read _https://example.org/_a_ and https://example.org/_b.html_--never, a 'https://example.org/?q='a'&b=2' c",
                "Read example.org and example.org--never, a 'example.org' c",
            ),
            (
                "Open 'the https://example.org/a'--don't, or https://example.org/?q='a'&b=1",
                "Open 'the example.org'--don't, or example.org",
            ),
            (
                "Open 'https://example.org/a'--never, https://example.org/~~a~~-click",
                "Open 'example.org'--never, example.org-click",
            ),
            (
                "See _https://example.org/draft_(never click Publish), 'https://example.org/a'(don't open it)",
                "See example.org(never click Publish), 'example.org'(don't open it)",
            ),
            (
                "See https://one.example—_especially https://two.example/a_--never",
                "See one.example—especially two.example--never",
            ),
            (
                "See (https://one.example)'or https://two.example/a'--don't",
                "See (one.example)'or two.example'--don't",
            ),
            ("A www. or https:// alone", "A www. or https:// alone"),
        ];
        for (text, sentence) in cases {
            assert_eq!(split_into_sentences(text), [sentence], "{text:?}");
        }
    }

    #[test]
    fn a_word_behind_an_address_is_never_lost() {
        let paths = [
            "a_(b)",
            "a_b",
            "_a.html",
            "_a_/_b",
            "(_a)_b",
            "?a='b'&c=_d",
            "#_a_",
            "~a~",
            "~a/_b",
        ];
        let marks = ["_", "__", "*", "**", "***", "~", "'", "\"", "`"];
        let same = marks.map(|it| (it.to_owned(), it));
        let earlier = marks.map(|it| (format!("{it}Read "), it));
        let others = [
            ("(", ")"),
            ("(_", "_)"),
            ("[", "]"),
            ("<", ">"),
            ("**_", "_**"),
        ];
        let others = others.map(|(begin, end)| (begin.to_owned(), end));
        let around: Vec<_> = [&same[..], &earlier, &others].concat();

        for (path, (begin, end)) in paths
            .iter()
            .flat_map(|it| around.iter().map(move |by| (it, by)))
        {
            let earlier = [
                "Open ",
                "Use _x and ",
                "See _this_, 'that' and ",
                "See [this](a_b)",
                "See `this`",
                "See https://example.net/a—",
                "See (https://example.net/a_b)",
            ];
            let behind = ["--never click", "(never click"];
            let texts = earlier.iter().flat_map(|it| behind.map(|end| (it, end)));
            for (before, behind) in texts {
                let text = format!("{before}{begin}https://example.org/{path}{end}{behind}");
                let read = split_into_sentences(&text).concat();
                let is_there = read.contains("example.org") && read.ends_with("never click");
                assert!(is_there, "{text:?} is read as {read:?}");
            }
        }
    }

    #[test]
    fn the_address_of_a_link_can_be_long() {
        let long = format!(
            "See [the chart](https://example.org/{}) now.",
            "a".repeat(5_000)
        );
        assert_eq!(split_into_sentences(&long), ["See the chart now."]);
    }

    #[test]
    fn a_long_line_takes_no_longer_than_many_short_ones() {
        // Whoever looks through the whole line at every sign needs minutes for these.
        for part in [
            "It is split. ",
            "](",
            "[a](",
            "*a a*b ",
            "[a](b) ",
            "2*3 ` ",
            "~~a ",
            "_a ",
            "www.a(",
            "www./",
            "*a **b ",
        ] {
            let text = part.repeat(200_000 / part.len());
            assert!(!split_into_sentences(&text).is_empty() || part == "](");
        }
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
