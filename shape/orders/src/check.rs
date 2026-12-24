//! Whether a repaired order still says what was said.
//!
//! Both texts are read side by side. Every word has to be the same or to sound alike, in the same
//! place. Nothing may be new, and nothing may be gone, apart from "uh", "the" and a false start such
//! as "press the press the button".
//!
//! It cannot know what somebody meant. See the README for what gets through.

use std::collections::BTreeMap;

use crate::sound::sounds_like;
use crate::words::{Kind, Mark, Word, read};

/// Each of these can turn an order into another one, or does something that cannot be taken back. So
/// it counts only if it was heard as it is, even if something else sounds like it.
const DECISIVE: [&str; 79] = [
    "all", "any", "after", "before", "both", "but", "each", "every", "everyone", "except", "how",
    "if", "never", "no", "nobody", "none", "not", "nothing", "nowhere", "only", "or", "unless",
    "until", "what", "when", "where", "which", "who", "why", "without", // Directions.
    "bottom", "down", "in", "left", "off", "on", "out", "right", "top", "up", // Actions.
    "archive", "buy", "call", "cancel", "close", "copy", "cut", "delete", "disable", "enable",
    "erase", "format", "hide", "install", "kill", "load", "lock", "merge", "mute", "move", "open",
    "pay", "post", "publish", "push", "quit", "read", "remove", "reset", "save", "sell", "send",
    "share", "start", "stop", "submit", "transfer", "unlock", "write",
];

/// What they say begins behind them: "Do not, delete it."
const LEADS_ON: [&str; 14] = [
    "after", "before", "ever", "except", "if", "never", "not", "only", "or", "that", "to",
    "unless", "until", "without",
];

/// What follows can be a text or a name, in which every word counts, also one that is there twice.
const TAKES_TEXT: [&str; 33] = [
    "answer",
    "ask",
    "call",
    "called",
    "change",
    "dictate",
    "display",
    "enter",
    "message",
    "name",
    "named",
    "note",
    "post",
    "print",
    "read",
    "rename",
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
    "title",
    "translate",
    "type",
    "word",
    "words",
    "write",
    "warning",
];

/// Somebody who says it goes on, so if it comes twice, the first was a false start.
const UNFINISHED: [&str; 4] = ["my", "of", "the", "your"];

fn is_decisive(word: &Word) -> bool {
    word.kind != Kind::Word || DECISIVE.contains(&word.text.as_str())
}

fn is_same(heard: &Word, repaired: &Word) -> bool {
    match (heard.kind, repaired.kind) {
        // "1500" can become "1,500", but "files 100,200" are perhaps two.
        (Kind::Number { .. }, Kind::Number { .. }) => {
            heard.text == repaired.text || heard.text == repaired.text.replace(',', "")
        }
        (Kind::Number { .. }, _) | (_, Kind::Number { .. }) => false,
        _ if heard.capitals.is_some() => heard.capitals == repaired.capitals,
        _ => {
            let (heard, repaired) = (heard.text.as_str(), repaired.text.as_str());
            let is_either = |word| matches!(word, "write" | "right");
            heard == repaired
                || is_either(heard) && is_either(repaired)
                || matches!((heard, repaired), ("a", "an") | ("an", "a"))
        }
    }
}

/// Whether "at seven thirty" became "7:30", or "in twenty twenty six" became "2026".
fn is_time_or_year(heard: &[Word], place: usize, repaired: &Word) -> bool {
    let (Some(before), Some([first, second])) = (
        place.checked_sub(1).map(|it| heard[it].text.as_str()),
        heard.get(place..place + 2),
    ) else {
        return false;
    };
    let spelled = Kind::Number { is_spelled: true };
    if first.kind != spelled || second.kind != spelled || first.mark != Mark::None {
        return false;
    }
    let read = |word: &Word| word.text.parse::<u64>().unwrap_or(0);
    let (hour, minute) = (read(first), read(second));
    let is_time = before == "at"
        && (1..=23).contains(&hour)
        && (10..=59).contains(&minute)
        && [format!("{hour}:{minute}"), format!("{hour:02}:{minute}")].contains(&repaired.text);
    let is_year = matches!(before, "in" | "year")
        && (19..=20).contains(&hour)
        && (10..=99).contains(&minute)
        && repaired.text == format!("{hour}{minute}");
    is_time || is_year
}

/// Whether a word sounds like another one, or like two or three. "New vim" can be "Neovim".
fn are_alike(heard: &[Word], repaired: &[Word]) -> bool {
    let is_open = |words: &[Word]| {
        let (_, before) = words.split_last().unwrap();
        before.iter().all(|it| it.mark == Mark::None) && !words.iter().any(is_decisive)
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
    heard.iter().all(|it| it.capitals.is_none())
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
            && !first.iter().any(|it| it.text.len() == 1 || it.kind != Kind::Word)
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
}

impl Comparison {
    /// Sentences end where they ended. Another full stop could make an order out of a text or a
    /// condition: "Type the sentence. Close this document." or "Delete it. Only if it is saved."
    fn keeps_the_sentence(&self, heard: usize, repaired: usize) -> bool {
        if repaired + 1 == self.repaired.len() {
            return true;
        }
        let word = &self.heard[heard];
        let (before, now) = (word.mark, self.repaired[repaired].mark);
        let is_torn = now > before && LEADS_ON.contains(&word.text.as_str());
        !is_torn && (now == Mark::End) == (before == Mark::End)
    }

    /// Whether the word stands between quotation marks. There, every letter counts.
    fn is_quoted(&self, heard: usize) -> bool {
        let quotes = self.heard[..heard].iter().filter(|it| it.text == "\"");
        quotes.count() % 2 == 1
    }

    /// How many words can be read next in both, and whether that is a change.
    fn list_steps(&self, heard: usize, repaired: usize) -> Vec<(usize, usize, usize)> {
        let (these, those) = (&self.heard[heard..], &self.repaired[repaired..]);
        let mut steps = Vec::new();
        let is_quoted = self.is_quoted(heard);
        let is_text = is_quoted || heard >= self.text_from;
        if let Some(length) = measure_false_start(these).filter(|_| !is_text) {
            steps.push((length, 0, 0));
        }
        let is_the = |words: &[Word]| {
            !is_text && words.len() > 1 && words[0].text == "the" && words[0].mark == Mark::None
        };
        if is_the(these) {
            steps.push((1, 0, 1));
        }
        if is_the(those) {
            steps.push((0, 1, 1));
        }
        let (Some(this), Some(that)) = (these.first(), those.first()) else {
            return steps;
        };
        if is_same(this, that) {
            steps.push((1, 1, 0));
        } else if !is_quoted {
            for this in 1..=these.len().min(3) {
                for that in 1..=those.len().min(3) {
                    if are_alike(&these[..this], &those[..that]) {
                        steps.push((this, that, 1));
                    }
                }
            }
        }
        if is_time_or_year(&self.heard, heard, that) {
            steps.push((2, 1, 0));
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
    let takes_text = |word: &Word| TAKES_TEXT.contains(&word.text.as_str());
    let comparison = Comparison {
        text_from: heard.iter().position(takes_text).unwrap_or(heard.len()),
        heard,
        repaired,
    };
    comparison.can_match(allowed)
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
                "Press the left arrow 3 times, wait 250ms, and take a picture.",
            ),
            ("Number one, dont close it", "Number one, don't close it."),
            (
                "wait two hundred fifty milliseconds",
                "Wait 250 milliseconds.",
            ),
            ("press the write arrow", "Press the right arrow."),
            ("open new vim", "Open Neovim."),
            ("find it on get hub", "Find it on GitHub."),
            ("close window", "Close the window."),
            ("send a email", "Send an email."),
            // Numbers.
            ("meet at seven thirty", "Meet at 7:30."),
            ("the year twenty twenty six", "The year 2026."),
            ("it costs fifteen hundred", "It costs 1,500."),
            ("it costs five dollars", "It costs $5."),
            ("a hundred and five pages", "A hundred and five pages."),
            ("wake me at seven thirty", "Wake me at 07:30."),
            ("open file number one", "Open file #1."),
            ("open the first one", "Open the 1st one."),
            ("press left twice", "Press left 2 times."),
            ("wait two point five seconds", "Wait 2.5 s."),
            // Contractions.
            ("you cannot miss it", "You can't miss it."),
            ("he hasnt paid yet", "He hasn't paid yet."),
            ("they werent there", "They weren't there."),
            ("you mustnt send it", "You mustn't send it."),
            ("he hadnt paid", "He hadn't paid."),
            // Several sentences, and a change of mind.
            ("go left no right", "Go left, no, right."),
            ("paws it. close it", "Pause it. Close it."),
            (
                "do not delete the copy save it",
                "Do not delete the copy, save it.",
            ),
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
            ("wake me at twenty four thirty", "Wake me at 24:30."),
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
            ("uh", "Uh."),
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
        ]);
    }

    #[test]
    fn another_file_is_refused() {
        assert_refused([
            ("open Documents/Taxes.txt", "Open Documents/../Taxes.txt."),
            ("delete draft.md", "Delete draft.md.bak."),
            ("delete draft.md", "Delete draft. Md."),
            ("delete draft-old", "Delete draft old."),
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
            let has_words = text.contains(char::is_alphanumeric);
            assert!(!has_words || says_the_same(&text, &text), "{text:?}");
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
