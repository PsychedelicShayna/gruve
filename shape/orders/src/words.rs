//! Reads a text as a row of words that can be compared.
//!
//! Only plain words are taken apart. Everything else, such as "-$5", "A1", "5 MB", "Taxes.txt" or a
//! quotation, stays letter for letter. Nobody has to know then what it means.

/// What stands behind a word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Mark {
    None,
    /// A comma.
    Pause,
    /// The end of a sentence or a line.
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Only letters, and apostrophes between them.
    Plain,
    Literal,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Word {
    /// Of a plain word without capitals and apostrophes, because recognisers write "dont".
    pub text: String,
    pub written: String,
    pub kind: Kind,
    pub mark: Mark,
    /// The character that is the mark, unless the line ended.
    pub sign: Option<char>,
}

impl Word {
    pub fn has_apostrophe(&self) -> bool {
        self.kind == Kind::Plain && self.written.contains(is_apostrophe)
    }

    /// "GitHub" and "REPORT", but not "Report".
    pub fn has_inner_capitals(&self) -> bool {
        self.written.chars().skip(1).any(char::is_uppercase)
    }
}

fn is_apostrophe(character: char) -> bool {
    matches!(character, '\'' | '’')
}

fn is_plain(written: &str) -> bool {
    written
        .chars()
        .all(|it| it.is_alphabetic() || is_apostrophe(it))
}

fn read_mark(character: char) -> Mark {
    match character {
        ',' => Mark::Pause,
        '.' | '!' | '?' | ';' | '…' => Mark::End,
        _ => Mark::None,
    }
}

/// Takes one comma or full stop from the end. "..." and "?!" stay as they are.
fn split_mark(piece: &str) -> (&str, Option<char>) {
    let mut characters = piece.chars();
    let sign = characters
        .next_back()
        .filter(|it| read_mark(*it) != Mark::None);
    let rest = characters.as_str();
    let is_single = rest
        .chars()
        .next_back()
        .is_some_and(|it| read_mark(it) == Mark::None);
    match sign.is_some() && is_single {
        true => (rest, sign),
        false => (piece, None),
    }
}

fn read_piece(piece: &str) -> Word {
    let (written, sign) = split_mark(piece);
    let (kind, text) = match is_plain(written) {
        true => {
            let letters = written.chars().filter(|it| !is_apostrophe(*it));
            (Kind::Plain, letters.collect::<String>().to_lowercase())
        }
        false => (Kind::Literal, written.to_owned()),
    };
    Word {
        text,
        written: written.to_owned(),
        kind,
        mark: sign.map_or(Mark::None, read_mark),
        sign,
    }
}

fn read_words(text: &str, words: &mut Vec<Word>) {
    for (number, line) in text
        .split(|it: char| it.is_whitespace() && it != ' ')
        .enumerate()
    {
        if number > 0
            && let Some(last) = words.last_mut()
        {
            last.mark = Mark::End;
        }
        words.extend(line.split(' ').filter(|it| !it.is_empty()).map(read_piece));
    }
}

/// From the first quotation mark to the last. With only one of them, nobody knows where it ends, so
/// the rest belongs to it.
fn find_quotation(text: &str) -> Option<(usize, usize)> {
    let characters: Vec<(usize, char)> = text.char_indices().collect();
    let is_letter = |place: Option<usize>| {
        let character = place.and_then(|it| characters.get(it));
        character.is_some_and(|(_, it)| it.is_alphanumeric())
    };
    let is_quote = |place: usize| match characters[place].1 {
        '"' | '“' | '”' | '„' | '‟' | '«' | '»' | '‹' | '›' | '`' | '´' | '‘' | '‚' => {
            true
        }
        it if is_apostrophe(it) => !(is_letter(place.checked_sub(1)) && is_letter(Some(place + 1))),
        _ => false,
    };
    let mut quotes = (0..characters.len()).filter(|it| is_quote(*it));
    let first = characters[quotes.next()?].0;
    let last = quotes.next_back().map_or(text.len(), |it| characters[it].0);

    // Together with what is attached to it.
    let begin = text[..first].rfind(char::is_whitespace);
    let begin = begin.map_or(0, |it| it + text[it..].chars().next().unwrap().len_utf8());
    let end = text[last..].find(char::is_whitespace);
    Some((begin, end.map_or(text.len(), |it| last + it)))
}

pub fn read(text: &str) -> Vec<Word> {
    let text = text.trim();
    let mut words = Vec::new();
    let Some((begin, end)) = find_quotation(text) else {
        read_words(text, &mut words);
        return words;
    };
    read_words(&text[..begin], &mut words);
    let (written, sign) = split_mark(&text[begin..end]);
    words.push(Word {
        text: written.to_owned(),
        written: written.to_owned(),
        kind: Kind::Literal,
        mark: sign.map_or(Mark::None, read_mark),
        sign,
    });
    read_words(&text[end..], &mut words);
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(text: &str) -> String {
        let show = |word: Word| match word.mark {
            Mark::None => word.text,
            Mark::Pause => word.text + " ,",
            Mark::End => word.text + " .",
        };
        let words: Vec<_> = read(text).into_iter().map(show).collect();
        words.join("|")
    }

    #[test]
    fn a_text_is_read_word_by_word() {
        for (text, words) in [
            ("Go left, now.", "go|left ,|now ."),
            ("don’t, We'll", "dont ,|well"),
            ("one\ntwo\u{a0}three", "one .|two .|three"),
            ("wait... or ?!", "wait...|or|?!"),
            ("-$5, 5 MB. A1", "-$5 ,|5|mb .|A1"),
            ("to - 3 dB", "to|-|3|db"),
            ("copy it to D: now", "copy|it|to|D:|now"),
            ("open Documents/Taxes.txt.", "open|Documents/Taxes.txt ."),
            ("cd ..", "cd|.."),
            ("", ""),
        ] {
            assert_eq!(show(text), words, "{text}");
        }
    }

    #[test]
    fn a_quotation_stays_whole() {
        for (text, words) in [
            ("Type \"He'll  go.\", now", "type|\"He'll  go.\" ,|now"),
            ("from “A” to “b”.", "from|“A” to “b” ."),
            ("find 'um' here", "find|'um'|here"),
            ("the dogs' Tail now.", "the|dogs' Tail now ."),
            ("print x\"y\"z now", "print|x\"y\"z|now"),
            ("\"", "\""),
        ] {
            assert_eq!(show(text), words, "{text}");
        }
    }
}
