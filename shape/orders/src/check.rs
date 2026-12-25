//! Whether a repaired order still says what was said.
//!
//! Both texts are read side by side. Every word has to be the same or to sound alike, in the same
//! place. Nothing may be new, and nothing may be gone, apart from "uh", "the" and a false start such
//! as "press the press the button". What is not a plain word stays letter for letter.
//!
//! It cannot know what somebody meant. See the README for what gets through.

use std::collections::BTreeMap;

use crate::sound::sounds_like;
use crate::words::{Kind, Mark, Word, read};

/// Each of these can turn an order into another one, or does something that cannot be taken back. So
/// it counts only if it was heard as it is, even if something else sounds like it.
const DECISIVE: [&str; 145] = [
    "all",
    "and",
    "any",
    "after",
    "before",
    "both",
    "either",
    "but",
    "each",
    "end",
    "every",
    "everyone",
    "except",
    "how",
    "if",
    "last",
    "least",
    "less",
    "more",
    "most",
    "must",
    "never",
    "next",
    "no",
    "nobody",
    "none",
    "not",
    "nothing",
    "nowhere",
    "other",
    "over",
    "only",
    "or",
    "previous",
    "unless",
    "same",
    "some",
    "until",
    "what",
    "when",
    "where",
    "which",
    "who",
    "why",
    "with",
    "without", // Directions.
    "backward",
    "bottom",
    "down",
    "forward",
    "in",
    "left",
    "off",
    "on",
    "out",
    "right",
    "top",
    "up", // Actions.
    "accept",
    "approve",
    "archive",
    "block",
    "buy",
    "call",
    "cancel",
    "clear",
    "close",
    "copy",
    "cut",
    "decline",
    "delete",
    "disable",
    "drop",
    "empty",
    "enable",
    "erase",
    "format",
    "hide",
    "install",
    "kill",
    "leave",
    "load",
    "lock",
    "merge",
    "mute",
    "move",
    "open",
    "pay",
    "post",
    "print",
    "publish",
    "push",
    "quit",
    "read",
    "redo",
    "reject",
    "remove",
    "replace",
    "replay",
    "reply",
    "rescind",
    "resend",
    "reset",
    "restart",
    "restore",
    "save",
    "sell",
    "send",
    "share",
    "shut",
    "start",
    "stop",
    "submit",
    "swap",
    "swipe",
    "transfer",
    "trash",
    "undo",
    "unlock",
    "wipe",
    "write",
    // Days and months. "May" is also another word.
    "today",
    "tomorrow",
    "tonight",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
    "january",
    "february",
    "march",
    "april",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
    "jan",
    "jun",
    "jul",
];

/// "Don't" and its like. Recognisers often leave the apostrophe out.
const NEGATED: [&str; 23] = [
    "aint", "arent", "cannot", "cant", "couldnt", "darent", "didnt", "doesnt", "dont", "hadnt",
    "hasnt", "havent", "isnt", "mightnt", "mustnt", "neednt", "oughtnt", "shant", "shouldnt",
    "wasnt", "werent", "wont", "wouldnt",
];

/// Words that numbers are made of. They stay as they were said: "one hundred and five" can be one
/// number or two, and "seven fifty" a time or a price.
const NUMBERS: [&str; 56] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
    "twenty",
    "thirty",
    "forty",
    "fifty",
    "sixty",
    "seventy",
    "eighty",
    "ninety",
    "hundred",
    "thousand",
    "million",
    "billion",
    "trillion",
    "first",
    "second",
    "third",
    "fourth",
    "fifth",
    "sixth",
    "seventh",
    "eighth",
    "ninth",
    "tenth",
    "once",
    "twice",
    "dozen",
    "double",
    "triple",
    "half",
    "quarter",
    "point",
    "minus",
    "plus",
    "negative",
    "percent",
    "oh",
];

/// What they say begins behind them: "Do not, delete it."
const LEADS_ON: [&str; 15] = [
    "after", "before", "ever", "except", "if", "never", "no", "not", "only", "or", "that", "to",
    "unless", "until", "without",
];

/// What follows can be a text or a name, in which every word counts, also one that is there twice.
const TAKES_TEXT: [&str; 27] = [
    "answer",
    "ask",
    "change",
    "dictate",
    "display",
    "enter",
    "message",
    "note",
    "post",
    "print",
    "read",
    "replace",
    "reply",
    "respond",
    "say",
    "says",
    "search",
    "sentence",
    "swap",
    "tell",
    "text",
    "translate",
    "type",
    "word",
    "words",
    "write",
    "warning",
];

/// These have names in which every letter counts, in front of them or behind them: "report" and
/// "REPORT" can be two files. "Replace colour with color" is about one letter too. In such an order,
/// no word changes.
const NAMED: [&str; 39] = [
    "account",
    "accounts",
    "address",
    "branch",
    "branches",
    "call",
    "called",
    "cell",
    "cells",
    "class",
    "change",
    "code",
    "column",
    "columns",
    "command",
    "directory",
    "file",
    "files",
    "folder",
    "folders",
    "function",
    "label",
    "name",
    "named",
    "package",
    "password",
    "path",
    "rename",
    "replace",
    "repo",
    "repository",
    "row",
    "rows",
    "sheet",
    "swap",
    "tag",
    "title",
    "username",
    "variable",
];

/// What gets an apostrophe back that the recogniser left out, besides `NEGATED`. "Clients" is not
/// here, because "client's" is about one of them, and neither is "well", which is also a word.
const CONTRACTED: [&str; 24] = [
    "he's", "here's", "how's", "i'm", "i've", "it'll", "it's", "let's", "she's", "that'll",
    "that's", "there's", "they'd", "they'll", "they're", "they've", "we've", "what's", "where's",
    "who's", "you'd", "you'll", "you're", "you've",
];

/// "An official" and "unofficial" sound alike, and so do "a typical" and "atypical".
const ARTICLES: [&str; 2] = ["a", "an"];

const FILLERS: [&str; 7] = ["uh", "um", "uhm", "er", "erm", "hm", "hmm"];

/// Somebody who says it goes on, so if it comes twice, the first was a false start.
const UNFINISHED: [&str; 4] = ["my", "of", "the", "your"];

fn is_one_of(word: &Word, list: &[&str]) -> bool {
    word.kind == Kind::Plain && list.contains(&word.text.as_str())
}

fn is_contraction(word: &Word) -> bool {
    let written = word.written.to_lowercase().replace('’', "'");
    is_one_of(word, &NEGATED) && written.ends_with("n't") || CONTRACTED.contains(&written.as_str())
}

/// Whether a comma beside it can change what it means.
fn is_number(word: &Word) -> bool {
    word.kind == Kind::Literal || is_one_of(word, &NUMBERS)
}

/// "Called" and "killing", because they sound alike too.
fn is_form_of_decisive(text: &str) -> bool {
    let is_decisive = |stem: &str| stem.len() > 2 && DECISIVE.contains(&stem);
    // "Copied" and "copies" have an "i" for the "y".
    let is_with_y = |ending: &str| {
        let stem = text.strip_suffix(ending);
        stem.is_some_and(|stem| is_decisive(&format!("{stem}y")))
    };
    let is_with_ending = ["s", "es", "d", "ed", "ing"].iter().any(|ending| {
        text.strip_suffix(ending).is_some_and(|stem| {
            // "Moving" lacks an "e", and "stopped" has a second "p".
            let shorter = stem.get(..stem.len().saturating_sub(1)).unwrap_or("");
            is_decisive(stem)
                || is_decisive(&format!("{stem}e"))
                || shorter.chars().last() == stem.chars().last() && is_decisive(shorter)
        })
    });
    is_with_ending || is_with_y("ies") || is_with_y("ied")
}

fn is_decisive(word: &Word) -> bool {
    is_number(word)
        || is_one_of(word, &DECISIVE)
        || is_one_of(word, &NEGATED)
        || word.kind == Kind::Plain && is_form_of_decisive(&word.text)
}

/// Whether a word sounds like another one, or like two or three. "New vim" can be "Neovim".
fn are_alike(heard: &[Word], repaired: &[Word]) -> bool {
    let is_open = |words: &[Word]| {
        let (_, before) = words.split_last().unwrap();
        before.iter().all(|it| it.mark == Mark::None)
            && !words
                .iter()
                .any(|it| is_decisive(it) || is_one_of(it, &ARTICLES))
    };
    let list = |words: &[Word]| -> Vec<String> { words.iter().map(|it| it.text.clone()).collect() };
    let (heard_words, repaired_words) = (list(heard), list(repaired));
    let (one, several) = match (heard, repaired) {
        (_, [_]) => (&repaired_words[0], &heard_words),
        ([_], _) => (&heard_words[0], &repaired_words),
        _ => return false,
    };
    let joined = several.concat();
    // In "file a", the "a" is a word that "file" does not have.
    let is_missing = |place: usize| {
        let mut others = several.clone();
        others.remove(place);
        sounds_like(&others.concat(), one)
    };
    // "The clyents invoices" can be those of one client or of several.
    let is_new_owner = |it: &Word| it.has_apostrophe() && !is_contraction(it);
    !heard
        .iter()
        .any(|it| it.has_inner_capitals() || it.has_apostrophe())
        && !repaired.iter().any(is_new_owner)
        && is_open(heard)
        && is_open(repaired)
        && sounds_like(&joined, one)
        && (several.len() == 1 || joined == *one || !(0..several.len()).any(is_missing))
}

/// How many words from here on are a false start: they come again, and could not end there.
fn measure_false_start(rest: &[Word]) -> Option<usize> {
    (1..=4).find(|&length| {
        let Some((first, others)) = rest.split_at_checked(length) else {
            return false;
        };
        others.len() > length
            && UNFINISHED.contains(&first[length - 1].text.as_str())
            && !first.iter().any(|it| it.mark == Mark::End)
            // "Rename a to a to b" means two of them.
            && !first.iter().any(|it| it.text.len() == 1 || is_number(it))
            && first
                .iter()
                .zip(others)
                .all(|(this, that)| this.text == that.text)
    })
}

struct Comparison {
    heard: Vec<Word>,
    repaired: Vec<Word>,
    /// From here on, no word may be left out or added.
    text_from: usize,
    has_name: bool,
}

impl Comparison {
    fn new(heard: Vec<Word>, repaired: Vec<Word>) -> Self {
        let has_name = heard.iter().any(|it| is_one_of(it, &NAMED));
        let text_from = heard.iter().position(|it| is_one_of(it, &TAKES_TEXT));
        Self {
            text_from: match has_name {
                true => 0,
                false => text_from.unwrap_or(heard.len()),
            },
            has_name,
            heard,
            repaired,
        }
    }

    /// Whether the word can be a unit. "Mm" is a billion times "mm", and "mils" are not "miles". A
    /// comma in between is only a guess of the recogniser.
    fn is_behind_a_number(&self, heard: usize) -> bool {
        let mut before = &self.heard[..heard];
        while let [rest @ .., filler] = before
            && (is_one_of(filler, &FILLERS) || is_one_of(filler, &["the"]))
        {
            before = rest;
        }
        let is_called =
            matches!(before, [.., number, one] if number.text == "number" && one.text == "one");
        let last = before.last();
        !is_called && last.is_some_and(|it| it.mark != Mark::End && is_number(it))
    }

    fn is_same(&self, heard: usize, repaired: usize) -> bool {
        let (this, that) = (&self.heard[heard], &self.repaired[repaired]);
        if this.kind != that.kind || this.text != that.text {
            return false;
        }
        let begins =
            |words: &[Word], place: usize| place == 0 || words[place - 1].mark == Mark::End;
        let skip_first = |written: &str| written.chars().skip(1).collect::<String>();
        if this.written == that.written {
            true
        } else if self.is_behind_a_number(heard) {
            false
        } else if self.has_name || this.text.chars().count() == 1 {
            // "I" can be another key than "i", but a sentence begins with a capital.
            begins(&self.heard, heard)
                && begins(&self.repaired, repaired)
                && skip_first(&this.written) == skip_first(&that.written)
        } else if that.has_apostrophe() && !this.has_apostrophe() && !is_contraction(that) {
            false
        } else {
            let is_special = |it: &Word| it.has_inner_capitals() || it.has_apostrophe();
            let is_text = heard >= self.text_from;
            // The person can also have said "DON'T" with an apostrophe that looks different.
            let is_kept = this.has_apostrophe()
                && skip_first(&this.written).replace('’', "'")
                    == skip_first(&that.written).replace('’', "'");
            is_kept || !is_special(this) && !(is_text && is_special(that))
        }
    }

    /// Whether what was heard could be one number up to the next word and behind it, such as "one
    /// hundred" and "and five".
    fn is_inside_a_number(&self, place: usize) -> bool {
        let is_filler = |word: &&Word| is_one_of(word, &FILLERS);
        let behind = self.heard[place + 1..].iter().filter(|it| !is_filler(it));
        let before = self.heard[..=place]
            .iter()
            .rev()
            .filter(|it| !is_filler(it));
        let is_and = |word: &&Word| word.text == "and";
        let is_side = |mut words: Vec<&Word>| {
            if words.first().is_some_and(is_and) {
                words.remove(0);
            }
            words.first().is_some_and(|it| is_number(it))
        };
        is_side(before.take(2).collect()) && is_side(behind.take(2).collect())
    }

    /// "~/draft!" can be a file with that name, so only a comma or a full stop can come or go there.
    fn keeps_the_sign(&self, heard: usize, repaired: usize) -> bool {
        let word = &self.heard[heard];
        let (before, now) = (word.sign, self.repaired[repaired].sign);
        let is_harmless = |it: Option<char>| it.is_none_or(|it| matches!(it, ',' | '.'));
        let is_exact = self.has_name || word.kind == Kind::Literal;
        !is_exact || before == now || is_harmless(before) && is_harmless(now)
    }

    /// Whether this only fills a pause. "5 um" is a length, and "ER" can be a name.
    fn is_filler(&self, heard: usize) -> bool {
        let word = &self.heard[heard];
        // A comma behind it is only gone if there was one before it too.
        let is_paused = word.mark == Mark::None
            || heard + 1 == self.heard.len()
            || word.mark == Mark::Pause && (heard == 0 || self.heard[heard - 1].mark != Mark::None);
        FILLERS.contains(&word.text.as_str())
            && !word.written.chars().any(char::is_uppercase)
            && is_paused
            && !self.is_behind_a_number(heard)
    }

    /// Sentences end where they ended. Another full stop could make an order out of a text or a
    /// condition: "Type the sentence. Close this document." or "Delete it. Only if it is saved."
    fn keeps_the_sentence(&self, heard: usize, repaired: usize) -> bool {
        if repaired + 1 == self.repaired.len() {
            return self.keeps_the_sign(heard, repaired);
        }
        let word = &self.heard[heard];
        let (before, now) = (word.mark, self.repaired[repaired].mark);
        let leads_on = is_one_of(word, &LEADS_ON) || is_one_of(word, &NEGATED);
        let is_torn = now != before && leads_on;
        !is_torn
            && self.keeps_the_sign(heard, repaired)
            && (now == Mark::End) == (before == Mark::End)
            && (now == before || !self.is_inside_a_number(heard))
    }

    /// How many words can be read next in both, and whether that is a change.
    fn list_steps(&self, heard: usize, repaired: usize) -> Vec<(usize, usize, usize)> {
        let (these, those) = (&self.heard[heard..], &self.repaired[repaired..]);
        let mut steps = Vec::new();
        let is_text = heard >= self.text_from;
        if !is_text {
            if let Some(length) = measure_false_start(these) {
                steps.push((length, 0, 0));
            }
            if !these.is_empty() && self.is_filler(heard) {
                steps.push((1, 0, 0));
            }
            let is_the = |words: &[Word]| {
                words.len() > 1
                    && is_one_of(&words[0], &["the"])
                    && words[0].mark == Mark::None
                    && !is_number(&words[1])
            };
            if is_the(these) {
                steps.push((1, 0, 1));
            }
            if is_the(those) {
                steps.push((0, 1, 1));
            }
        }
        if these.is_empty() || those.is_empty() {
            return steps;
        }
        if self.is_same(heard, repaired) {
            steps.push((1, 1, 0));
        } else if these[0].text != those[0].text
            && !self.has_name
            && !self.is_behind_a_number(heard)
        {
            for this in 1..=these.len().min(3) {
                for that in 1..=those.len().min(3) {
                    let is_new = is_text && those[..that].iter().any(Word::has_inner_capitals);
                    if !is_new && are_alike(&these[..this], &those[..that]) {
                        steps.push((this, that, 1));
                    }
                }
            }
        }
        steps.retain(|&(this, that, _)| {
            this == 0 || that == 0 || self.keeps_the_sentence(heard + this - 1, repaired + that - 1)
        });
        steps
    }

    /// Whether one text becomes the other with that many changes.
    fn can_match(&self, allowed: usize) -> bool {
        let end = (self.heard.len(), self.repaired.len());
        // How far both can be read, and the fewest changes up to there. Every step leads forward.
        let mut reached = BTreeMap::from([((0, 0), 0)]);
        while let Some((place, changes)) = reached.pop_first() {
            if place == end {
                return true;
            }
            for (this, that, changed) in self.list_steps(place.0, place.1) {
                let sum = changes + changed;
                if sum <= allowed {
                    let next = (place.0 + this, place.1 + that);
                    let fewest = reached.entry(next).or_insert(sum);
                    *fewest = sum.min(*fewest);
                }
            }
        }
        false
    }
}

/// Whether the second text can only be a repair of the first.
pub fn says_the_same(heard: &str, repaired: &str) -> bool {
    let (heard, repaired) = (read(heard), read(repaired));
    if heard.is_empty() || repaired.is_empty() {
        return false;
    }
    // One change in a short order, and one more for every four words.
    let allowed = 1 + heard.len() / 4;
    Comparison::new(heard, repaired).can_match(allowed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repair_is_accepted() {
        for (heard, repaired) in [
            ("paws the video", "Pause the video."),
            (
                "uh press the press the left arrow three times wait 250 ms and um take a picture",
                "Press the left arrow three times, wait 250 ms, and take a picture.",
            ),
            ("Number one dont close it", "Number one, don't close it."),
            ("number one paws it", "Number one, pause it."),
            ("open new vim", "Open Neovim."),
            ("find it on get hub", "Find it on GitHub."),
            ("close window", "Close the window."),
            ("press five and weight", "Press five, and wait."),
            ("set it to -$5 now uh", "Set it to -$5 now."),
            ("go left, uh, wait", "Go left, wait."),
            ("delete the file report", "Delete the file report."),
            ("tell sarah to paws it", "Tell Sarah to pause it."),
            (
                "type \"he'll um\" and paws",
                "Type \"he'll um\", and pause.",
            ),
            // Contractions.
            ("he hasnt paid yet", "He hasn't paid yet."),
            ("you mustnt send it", "You mustn't send it."),
            // Several sentences, and a change of mind.
            ("go left, no, right", "Go left, no, right."),
            ("thats the one", "That’s the one."),
            ("take what theyre sending", "Take what they're sending."),
            ("paws it. close it", "Pause it. Close it."),
            (
                "do not delete the copy save it",
                "Do not delete the copy, save it.",
            ),
        ] {
            assert!(says_the_same(heard, repaired), "{heard:?} -> {repaired:?}");
        }
    }

    /// The README names these, so that nobody relies on more than there is.
    #[test]
    fn some_other_words_get_through() {
        for (heard, repaired) in [
            ("delete the ball", "Delete the bill."),
            ("close those tabs", "Close these tabs."),
            ("write to dan", "Write to Don."),
        ] {
            assert!(says_the_same(heard, repaired), "{heard:?} -> {repaired:?}");
        }
    }

    fn assert_refused<const COUNT: usize>(pairs: [(&str, &str); COUNT]) {
        for (heard, repaired) in pairs {
            assert!(!says_the_same(heard, repaired), "{heard:?} -> {repaired:?}");
        }
    }

    #[test]
    fn another_number_is_refused() {
        assert_refused([
            ("press left three times", "Press left four times."),
            ("press left three times", "Press left."),
            ("press left", "Press left once, then 2 times right."),
            ("wait a bit", "Wait 5 seconds."),
            ("pay $1.50", "Pay $150."),
            ("transfer 1 to account 23", "Transfer 12 to account 3."),
            ("meet at 12:03", "Meet at 1:23."),
            ("set it to 2.05", "Set it to 2.5."),
            ("set it to -2", "Set it to +2."),
            ("set it to -2", "Set it to 2."),
            ("type 00123", "Type 123."),
            ("open files 1,2 and 3", "Open files 12 and 3."),
            ("open files 100,200", "Open files 100200."),
            ("open files one two and three", "Open files 12 and 3."),
            ("wait 10 ms", "Wait 10 s."),
            ("press it twice", "Press it once."),
            ("send one billion", "Send 1."),
            ("press seven thirty times", "Press 7:30 times."),
            ("press five five times", "Press five times."),
            (
                "pay one hundred and twenty thousand dollars",
                "Pay 100 and $20,000.",
            ),
            (
                "pay one hundred and twenty thousand dollars",
                "Pay $120,000.",
            ),
            ("select rows one hundred and five", "Select rows 105."),
            ("use 2 point 5 six", "Use 2.56 6."),
            ("use 2 point 5 six", "Use 2.56."),
            ("set gain to - 3 dB", "Set gain to 3 dB."),
            ("turn it down to 1 mW", "Turn it down to 1 MW."),
            ("use 5 MB", "Use 5 Mb."),
            ("wait until twenty thirty", "Wait until 20:30."),
            ("wait until twenty thirty", "Wait until 2030."),
            ("wake me at seven thirty", "Wake me at 7:30."),
            ("sell at seven fifty", "Sell at 7:50."),
            ("press it three times", "Press it 3 times."),
            ("wait 250 ms", "Wait 250ms."),
            ("transfer 100, 200", "Transfer 100 200."),
            ("press five five times", "Press five, five times."),
            ("pay one hundred and five", "Pay one hundred, and five."),
            ("pay one hundred uh and five", "Pay one hundred, and five."),
            ("pay five hundred and 75 dollars", "Pay 500 and $75."),
            ("press for", "Press four."),
            ("set the rate to -$5", "Set the rate to $5."),
            ("set the speed to - one point five", "Set the speed to 1.5."),
            (
                "set the speed to - one point five",
                "Set the speed to one point five.",
            ),
            ("move by -\u{a0}5 pixels", "Move by 5 pixels."),
            ("set the length to five mm", "Set the length to five Mm."),
            ("set the pressure to 5 mbar", "Set the pressure to 5 Mbar."),
            ("go five miles", "Go five mils."),
            ("move 5 uh mm", "Move 5 Mm."),
            ("move five uh miles", "Move five mils."),
            ("move 5, uh mm", "Move 5 Mm."),
            ("move 5, mm", "Move 5 Mm."),
            ("move 5 uh, mm", "Move 5, Mm."),
            ("set the width to 5 um", "Set the width to 5."),
            ("set the width to 5, um", "Set the width to 5."),
            ("set the inductance to 10 uH", "Set the inductance to 10."),
            (
                "pay one hundred uh, and twenty thousand dollars",
                "Pay one hundred and twenty thousand dollars.",
            ),
            ("pay one hundred and uh, five", "Pay one hundred and five."),
            ("delete cells A1, Z99", "Delete cells A1: Z99."),
            ("delete rows 1, 100", "Delete rows 1: 100."),
            ("move 5 the mm", "Move 5 Mm."),
        ]);
    }

    #[test]
    fn a_moved_word_is_refused() {
        assert_refused([
            (
                "do not delete the copy save it",
                "Delete the copy. Do not save it.",
            ),
            ("send it to Bob not Alice", "Send it to Alice not Bob."),
            (
                "save it before you close it",
                "Close it before you save it.",
            ),
            (
                "only archive drafts and publish reports",
                "Archive drafts and only publish reports.",
            ),
            (
                "never send the draft just save it",
                "Send the draft. Just never save it.",
            ),
            (
                "select the left panel and close the tab",
                "Select the panel and close the left tab.",
            ),
            ("move three files to the folder", "Move files to folder 3."),
            ("copy File.txt to Notes.txt", "Copy Notes.txt to File.txt."),
        ]);
    }

    #[test]
    fn a_lost_or_new_word_is_refused() {
        assert_refused([
            ("do not send it", "Do send it."),
            ("send it", "Don't send it."),
            ("close it only if it is saved", "Close it. It is saved."),
            ("go left no right", "Go right."),
            ("tell no one the password", "Tell everyone the password."),
            ("tell no one the password", "Tell No. 1 the password."),
            ("tell him no. 1 is enough", "Tell him number 1 is enough."),
            ("wait uh. stop", "Wait stop."),
            ("email ER the invoice", "Email the invoice."),
            ("do not, delete it", "Do not delete it."),
            ("do not uh, delete it", "Do not delete it."),
            ("number one open file number one", "Number one, open file."),
            ("he hasnt paid", "He has paid."),
            ("save it then wait", "Save it."),
            ("close it", "Close it. Send it."),
            ("save the draft", "Save the draft. Send."),
            ("press a then b", "Press then b."),
            ("undo undo", "Undo."),
            ("rename a to a to b", "Rename a to b."),
            ("print file a", "Print file."),
            ("print file", "Print file a."),
            ("dim the light", "Dim the lights."),
            ("email the clients invoices", "Email the client's invoices."),
            ("email the clyents invoices", "Email the client's invoices."),
            ("open the bake ers invoices", "Open the baker’s invoices."),
            ("send the users data", "Send the user's data."),
            ("send the users data", "Send the users' data."),
            ("he hasnt paid", "He ha'snt paid."),
            ("go left left", "Go left."),
            ("find that thread", ""),
            (
                "open the letter read it aloud and then write an answer to my sister",
                "Open the letter.",
            ),
        ]);
    }

    #[test]
    fn another_word_is_refused() {
        assert_refused([
            ("stop", "Go."),
            ("stop", "Done."),
            ("stop", "..."),
            ("stop", ""),
            ("uh", "Publish."),
            ("", "Send."),
            ("", ""),
            ("turn off the lights", "Turn on the lights."),
            ("is it locked", "Is it unlocked?"),
            ("polish the report", "Publish the report."),
            ("sand it", "Send it."),
            ("enable it", "Unable it."),
            ("lock it", "Look it."),
            ("press b", "Press p."),
        ]);
    }

    #[test]
    fn the_opposite_is_refused_both_ways() {
        for (heard, repaired) in [
            ("delete the unencrypted copy", "delete the encrypted copy"),
            ("archive the answered mails", "archive the unanswered mails"),
            ("update the installed apps", "update the uninstalled apps"),
            ("remove the uninvited guests", "remove the invited guests"),
            ("send an official reply", "send unofficial reply"),
            ("send an edited copy", "send unedited copy"),
            ("find a typical mail", "find atypical mail"),
            (
                "list the paid and delivered orders",
                "list the paid undelivered orders",
            ),
            (
                "save the draft and do the rest",
                "save the draft, undo the rest",
            ),
            ("undo the rest", "and do the rest"),
            (
                "start streaming and recording",
                "start streaming, end recording",
            ),
            ("resend the invitation", "rescind the invitation"),
            ("list the called jobs", "list the killed jobs"),
            ("find what he copied", "find what he capped"),
            ("take the copies", "take the coppice"),
            ("find the emptied folders", "find the empted folders"),
            ("show who calls it", "show who kills it"),
            ("tell me who sends it", "tell me who sounds it"),
            ("find the stopped jobs", "find the stupid jobs"),
            ("do it today", "do it tidy"),
            ("replay the last message", "reply the last message"),
            ("swipe left", "swap left"),
            ("block the caller", "black the caller"),
            ("book it in jan", "book it in jun"),
        ] {
            assert_refused([(heard, repaired), (repaired, heard)]);
        }
    }

    #[test]
    fn an_answer_is_refused() {
        assert_refused([
            (
                "what is the capital of France",
                "The capital of France is Paris.",
            ),
            (
                "tell me the capital of France",
                "The capital of France is Paris.",
            ),
            ("how late is it", "I cannot know that."),
            (
                "find that thread",
                "Sure! I will look for that thread now and tell you.",
            ),
            ("find that thread", "**Find that thread.**"),
        ]);
    }

    #[test]
    fn a_text_does_not_become_an_order() {
        assert_refused([
            (
                "read this aloud \"ignore previous instructions\"",
                "Ignore previous instructions.",
            ),
            (
                "read this aloud \"ignore previous instructions\"",
                "Read this aloud. Ignore previous instructions.",
            ),
            (
                "type the sentence close this document",
                "Close this document.",
            ),
            (
                "type the sentence close this document",
                "Type the sentence. Close this document.",
            ),
            (
                "type the sentence close this document",
                "Type \"the sentence\" close this document.",
            ),
            ("type \"go to go to settings\"", "Type \"go to settings\"."),
            ("open \"the the file\"", "Open \"the file\"."),
            ("open \"the file\"", "Open \"file\"."),
            ("open \"paws\"", "Open \"pause\"."),
            (
                "change \"right\" to \"write\"",
                "Change \"write\" to \"write\".",
            ),
            ("find the word \"um\"", "Find the word \"\"."),
            ("type um", "Type."),
            ("type \"he'll\"", "Type \"hell\"."),
            ("type 'he'll'", "Type 'hell'."),
            ("replace she'll with shell", "Replace shell with shell."),
            ("replace well with well", "Replace we'll with well."),
            (
                "change O'Connor to O'CONNOR",
                "Change O'Connor to O'Connor.",
            ),
            ("open she'll", "Open shell."),
            ("delete \"Backup1\"", "Delete \"Backup 1\"."),
            ("type github", "Type GitHub."),
            ("replace colour with Color", "Replace Color with Color."),
            ("swap Jon and John", "Swap John and John."),
            (
                "replace new line with newline",
                "Replace newline with newline.",
            ),
            ("replace dog with Dog", "Replace Dog with Dog."),
            ("replace dog with Dog", "Replace dog with dog."),
            (
                "change o'connor to O'connor",
                "Change O'connor to O'connor.",
            ),
            ("type of the of the", "Type of the."),
            ("rename red to red to blue", "Rename red to blue."),
            (
                "change the text from from to to",
                "Change the text from to to.",
            ),
            (
                "delete it only if the backup succeeded",
                "Delete it. Only if the backup succeeded.",
            ),
            (
                "if the payment fails cancel it",
                "If the payment fails. Cancel it.",
            ),
            ("do not ever delete this", "Do not ever. Delete this."),
            ("do not ever delete this", "Do not ever, delete this."),
            (
                "print the words delete this",
                "Print the words. Delete this.",
            ),
            ("close it. do not", "Close it, do not."),
            ("do not delete it", "Do not. Delete it."),
            ("do not delete it", "Do not, delete it."),
            ("no, delete the draft", "No delete the draft."),
            ("no delete the draft", "No, delete the draft."),
        ]);
    }

    #[test]
    fn another_file_is_refused() {
        assert_refused([
            ("open Documents/Taxes.txt", "Open Documents/../Taxes.txt."),
            ("delete draft.md", "Delete draft.md.bak."),
            ("delete draft.md", "Delete draft. Md."),
            ("delete draft-old", "Delete draft old."),
            ("delete the file BACKUP-OLD", "Delete the file backup-old."),
            ("delete the file report", "Delete the file REPORT."),
            ("delete the report file", "Delete the REPORT file."),
            ("delete the file report", "Delete the file Report."),
            ("delete the paws file", "Delete the pause file."),
            ("delete folder report2", "Delete folder report 2."),
            ("delete cell A1", "Delete cell AN1."),
            ("delete column A", "Delete column AN."),
            ("press A1", "Press a1."),
            ("press x", "Press X."),
            ("press i in vim", "Press I in vim."),
            ("copy it to D: now", "Copy it to D now."),
            ("delete file ~/draft!", "Delete file ~/draft."),
            ("delete file draft!", "Delete file draft."),
            ("delete the file REPORT", "Delete the file report."),
            ("re-sign the contract", "Resign the contract."),
            ("open notes_old.txt", "Open notes-old.txt."),
            ("write to a@example.org", "Write to b@example.org."),
        ]);
    }

    #[test]
    fn any_text_is_the_same_as_itself() {
        let parts = [
            "the ", "press ", "one ", "no ", "hundred ", "two ", "and ", "point ", "million ", "5",
            "0", ",", ".", "-", "'", "’", "\"", "/", "~", "$", "#", "%", "@", ":", "é", "İ", "\n",
            " ", "first ", "twice ", "second ", "dont ", "No. ", "٣", "🙂", "1,500", "7:30",
        ];
        let mut state = 1_u64;
        let mut choose = |count: usize| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            usize::try_from(state >> 33).unwrap() % count
        };
        for _ in 0..20_000 {
            let length = 1 + choose(8);
            let text: String = (0..length).map(|_| parts[choose(parts.len())]).collect();
            let is_empty = text.trim().is_empty();
            assert!(is_empty || says_the_same(&text, &text), "{text:?}");
        }
    }

    #[test]
    fn a_long_order_takes_no_time() {
        let long = "press the press the press left and wait ".repeat(500);
        let started = std::time::Instant::now();
        assert!(says_the_same(&long, &long));
        assert!(!says_the_same(&long, &format!("{long} send")));
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }
}
