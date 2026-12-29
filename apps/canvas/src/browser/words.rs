//! Part cover, the words: what can be said about the pages without the assistant.
//!
//! "Hide the pages" works always and from anywhere, because it protects privacy. "Use the page NAME" takes the hands in
//! the window it was said in. "Done", "go back" and "reload" are ordinary words: they are page words only while a page
//! has the hands, and go to the assistant at any other time.
//!
//! skeleton: `find` knows the words, `heard` carries out nothing but hiding. The part builds the rest.

use std::sync::Mutex;

use crate::assistant::Page as Window;
use crate::hub::Hub;

use super::{Browser, Who};

/// A whole utterance that is about the pages.
#[derive(Clone, Debug, PartialEq)]
pub enum Word {
    /// Covers every page.
    Hide,
    /// Takes the hands of the page with this name.
    Use(String),
    /// Lets the hands go.
    Done,
    Back,
    Reload,
}

/// What the part remembers between hearing words and being asked whether it acted on them.
#[derive(Default)]
pub struct Heard {
    acted: Mutex<Vec<String>>,
}

/// The page word these words are, as things stand: the names are those of this canvas, and the ordinary words count
/// only while a page has the hands.
pub fn find(browser: &Browser, text: &str) -> Option<Word> {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric() && c != '-')
        .filter(|w| !w.is_empty() && !w.eq_ignore_ascii_case("please"))
        .map(str::to_lowercase)
        .collect();
    let said = words.join(" ");
    if !browser.on() {
        return None;
    }
    if said == "hide the pages" {
        return Some(Word::Hide);
    }
    if let Some(name) = said.strip_prefix("use the page ") {
        return browser.names().into_iter().find(|known| known == name).map(Word::Use);
    }
    let in_hands = browser.hands.out().is_some();
    match said.as_str() {
        "done" if in_hands => Some(Word::Done),
        "go back" if in_hands => Some(Word::Back),
        "reload" if in_hands => Some(Word::Reload),
        _ => None,
    }
}

/// Carries out page words. `from` is the window they were said in, typed or in its live conversation; words from
/// elsewhere have none, and can only hide. Returns whether these were page words, in which case they are not for the
/// assistant. skeleton: only hiding is carried out; the part tells `from` what to do for the others.
pub fn heard(hub: &Hub, text: &str, _from: Option<&Window>) -> bool {
    match find(&hub.browser, text) {
        Some(Word::Hide) => {
            let _ = hub.browser.cover(Who::Anyone, None);
            true
        }
        _ => false,
    }
}

/// Whether these words were carried out by [`heard`] a moment ago. The live conversation asks this when the same words
/// reach the assistant, so that it does not answer what is done already. skeleton: never.
pub fn acted(_hub: &Hub, _text: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::super::tests::on;
    use super::*;

    #[tokio::test]
    async fn ordinary_words_are_page_words_only_while_a_page_has_the_hands() {
        let (browser, _peer) = on();
        assert_eq!(find(&browser, "Hide the pages, please."), Some(Word::Hide));
        assert_eq!(find(&browser, "Use the page docs."), Some(Word::Use("docs".into())));
        for other in ["use the page elsewhere", "done", "Go back.", "reload", "hide the pages of the report", ""] {
            assert_eq!(find(&browser, other), None, "{other}");
        }
        // Without the switch nothing is a page word.
        assert_eq!(find(&Browser::new(), "hide the pages"), None);
    }
}
