//! Part cover, the words: what can be said about the pages without the assistant.
//!
//! There are five, each a whole utterance, and no synonyms. "Hide the pages" works always and from anywhere, because it
//! protects privacy. "Use the page NAME" takes the hands in the window it was said in. "Done", "go back" and "reload" are
//! ordinary words: they are page words only while a page has the hands, where they mean that page, and go to the
//! assistant at any other time.
//!
//! Nothing here shows or uses a page. Hiding and letting go only take away, so they are done at once, whoever spoke.
//! Everything else is passed on to the window the words were said in, as `{"type":"page-word","word":…,"page":…}`, and
//! that window asks on its own socket to the pages, exactly as a movement in it would. Words without a window, such as
//! those of another program, can therefore hide and let go and nothing more.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::json;

use crate::assistant::Page as Window;
use crate::hub::Hub;

use super::{Browser, Who, hands};

/// How long words that were carried out are remembered for [`acted`]. The live voice passes them on within a moment.
const REMEMBERED: Duration = Duration::from_secs(20);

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

/// What the part remembers: the words it carried out a moment ago, and which windows are in.
#[derive(Default)]
pub struct Heard {
    acted: Mutex<Vec<(String, Instant)>>,
    /// The windows that enrolled and have not left, by their number. `cover` keeps it, to know the last one leaving.
    windows: Mutex<Vec<u64>>,
}

impl Heard {
    /// A window has enrolled.
    pub(super) fn came(&self, window: u64) {
        let mut windows = self.windows.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if !windows.contains(&window) {
            windows.push(window);
        }
    }

    /// A window has gone. Returns whether none is left.
    pub(super) fn went(&self, window: u64) -> bool {
        let mut windows = self.windows.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        windows.retain(|other| *other != window);
        windows.is_empty()
    }

    fn remember(&self, said: String, now: Instant) {
        let mut acted = self.acted.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        acted.retain(|(_, at)| now.duration_since(*at) < REMEMBERED);
        acted.push((said, now));
    }

    /// Whether these words were carried out a moment ago. Each time they were counts once.
    fn recall(&self, said: &str, now: Instant) -> bool {
        let mut acted = self.acted.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        acted.retain(|(_, at)| now.duration_since(*at) < REMEMBERED);
        let found = acted.iter().position(|(words, _)| words == said);
        found.map(|at| acted.remove(at)).is_some()
    }
}

/// The words as they count: small letters, one space between them, no punctuation and no "please". A name keeps its `-`.
fn plain(text: &str) -> String {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric() && c != '-')
        .filter(|w| !w.is_empty() && !w.eq_ignore_ascii_case("please"))
        .map(str::to_lowercase)
        .collect();
    words.join(" ")
}

/// The page word that `said` is, among pages with these names. `in_hands` says whether a page is being used.
fn word(said: &str, names: &[String], in_hands: bool) -> Option<Word> {
    if said == "hide the pages" {
        return Some(Word::Hide);
    }
    if let Some(name) = said.strip_prefix("use the page ") {
        // A name is written with `-` and said without: "my-docs" is "my docs".
        let spoken = |name: &str| name.replace('-', " ");
        return names.iter().find(|known| spoken(known) == spoken(name)).cloned().map(Word::Use);
    }
    match said {
        "done" if in_hands => Some(Word::Done),
        "go back" if in_hands => Some(Word::Back),
        "reload" if in_hands => Some(Word::Reload),
        _ => None,
    }
}

/// The page word these words are, as things stand: the names are those of this canvas, and the ordinary words count
/// only while a page has the hands.
pub fn find(browser: &Browser, text: &str) -> Option<Word> {
    if !browser.on() {
        return None;
    }
    word(&plain(text), &browser.names(), browser.hands.out().is_some())
}

/// Carries out page words. `from` is the window they were said in, typed or in its live conversation; words from
/// elsewhere have none, and can only hide and let go. Returns whether these were page words, in which case they are not
/// for the assistant.
pub fn heard(hub: &Hub, text: &str, from: Option<&Window>) -> bool {
    let Some(word) = find(&hub.browser, text) else { return false };
    carry(hub, text, word, from);
    true
}

/// The same for words of a live conversation, which reach the assistant once more a moment later: only these are
/// remembered for [`acted`], so that typed words or words from elsewhere never swallow what is said to it afterwards.
pub fn heard_live(hub: &Hub, text: &str, from: Option<&Window>) -> bool {
    let done = heard(hub, text, from);
    if done {
        hub.browser.heard.remember(plain(text), Instant::now());
    }
    done
}

/// Whether these words hide the pages. That works always, also for a window that still shows a canvas that was put
/// away since.
pub fn hides(hub: &Hub, text: &str) -> bool {
    find(&hub.browser, text) == Some(Word::Hide)
}

/// Lets the hands go, whoever has them. It only takes away, so anyone may say it.
fn let_go(browser: &Browser) {
    hands::release(browser, None);
}

/// Does what a page word says and tells every window that it was heard.
fn carry(hub: &Hub, text: &str, word: Word, from: Option<&Window>) {
    hub.tell(json!({"type": "heard", "text": text.trim()}));
    let pass = |word: &str, page: Option<&str>| match from {
        Some(window) => window.tell(&json!({"type": "page-word", "word": word, "page": page})),
        // Only a window that shows pages can use one, and these words came from none.
        None => {
            hub.tell(json!({"type": "problem", "text": "Say that in the window that shows the page."}));
        }
    };
    match word {
        Word::Hide => drop(hub.browser.cover(Who::Anyone, None)),
        Word::Use(name) => pass("hands", Some(&name)),
        Word::Done => {
            let_go(&hub.browser);
            // The window they were said in lets go at once if it has the hands, without waiting to hear of it.
            if let Some(window) = from {
                window.tell(&json!({"type": "page-word", "word": "done", "page": null}));
            }
        }
        Word::Back => pass("back", None),
        Word::Reload => pass("reload", None),
    }
}

/// Whether these words were carried out by [`heard`] a moment ago. The live conversation asks this when the same words
/// reach the assistant, so that it does not answer what is done already. One hearing answers one asking.
pub fn acted(hub: &Hub, text: &str) -> bool {
    hub.browser.heard.recall(&plain(text), Instant::now())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::Value;
    use tokio::sync::broadcast::Receiver;

    use super::super::tests::on;
    use super::super::{Cover, Setup, site};
    use super::*;

    /// A canvas with the pages `docs` and `my-docs`, and what every window of it is told.
    fn canvas() -> (Hub, Receiver<Arc<str>>) {
        let hub = Hub::open(None).unwrap();
        let sites =
            ["docs=https://docs.example/start", "my-docs=https://docs.example/mine"].map(|flag| site(flag).unwrap());
        hub.browser.start(Setup { program: "unused".into(), sites: sites.into() }).unwrap();
        let told = hub.watch().1;
        (hub, told)
    }

    /// What arrived, without what is about the canvas itself.
    fn all<T: AsRef<str>>(mut next: impl FnMut() -> Option<T>) -> Vec<Value> {
        let mut found = Vec::new();
        while let Some(text) = next() {
            let message: Value = serde_json::from_str(text.as_ref()).unwrap();
            if ["heard", "problem", "page-word"].iter().any(|kind| message["type"] == *kind) {
                found.push(message);
            }
        }
        found
    }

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

    #[test]
    fn the_words_are_few_and_whole_and_a_name_is_said_without_its_hyphen() {
        let names = ["docs".to_owned(), "my-docs".to_owned()];
        let found = |text: &str, in_hands| word(&plain(text), &names, in_hands);
        for in_hands in [false, true] {
            assert_eq!(found("Hide the pages!", in_hands), Some(Word::Hide));
            assert_eq!(found("use the page docs", in_hands), Some(Word::Use("docs".into())));
            assert_eq!(found("Use the page my docs, please.", in_hands), Some(Word::Use("my-docs".into())));
            assert_eq!(found("use the page my-docs", in_hands), Some(Word::Use("my-docs".into())));
            // No synonyms, nothing inside a sentence, and no page that is not there.
            for other in [
                "hide the page",
                "hide pages",
                "use the page",
                "use the page budget",
                "use docs",
                "I am done with the form",
                "go back to the first card",
                "reload the page",
                "refresh",
                "back",
            ] {
                assert_eq!(found(other, in_hands), None, "{other}");
            }
        }
        for (said, means) in [("Done.", Word::Done), ("Go back, please", Word::Back), ("reload", Word::Reload)] {
            assert_eq!(found(said, true), Some(means), "{said}");
            assert_eq!(found(said, false), None, "{said}");
        }
    }

    #[tokio::test]
    async fn hiding_works_from_anywhere_and_other_words_from_elsewhere_use_nothing() {
        let (hub, mut told) = canvas();
        hub.browser.change("docs", |p| p.cover.covered = false).unwrap();
        assert!(heard(&hub, " Hide the pages. ", None));
        assert_eq!(hub.browser.see("docs", |p| p.cover), Ok(Cover { generation: 1, covered: true }));
        assert_eq!(all(|| told.try_recv().ok()), [json!({"type": "heard", "text": "Hide the pages."})]);

        // No window said it, so no window takes the hands, and the person hears why.
        assert!(heard(&hub, "use the page docs", None));
        let said = all(|| told.try_recv().ok());
        assert_eq!((said.len(), &said[1]["type"]), (2, &json!("problem")));
        assert_eq!(hub.browser.see("docs", |p| (p.cover.covered, p.hands)), Ok((true, None)));

        // No page has the hands: these are for the assistant, and nothing is done or told.
        for ordinary in ["done", "go back", "reload", "hide the pages and the cards"] {
            assert!(!heard(&hub, ordinary, None), "{ordinary}");
        }
        assert!(all(|| told.try_recv().ok()).is_empty());
    }

    #[tokio::test]
    async fn words_said_in_a_window_are_passed_on_to_that_window_only() {
        let (hub, mut told) = canvas();
        let ((window, mut own), (_other, mut others)) = (Window::new(), Window::new());
        assert!(heard(&hub, "Use the page my docs.", Some(&window)));
        assert_eq!(all(|| own.try_recv().ok()), [json!({"type": "page-word", "word": "hands", "page": "my-docs"})]);
        // The page is as covered as before: only the window's own asking reveals it.
        assert_eq!(hub.browser.see("my-docs", |p| p.cover), Ok(Cover::default()));
        assert!(!heard(&hub, "use the page budget", Some(&window)));

        // With a page in the hands, the ordinary words mean it.
        carry(&hub, "Go back.", Word::Back, Some(&window));
        carry(&hub, "reload", Word::Reload, Some(&window));
        carry(&hub, "done", Word::Done, Some(&window));
        let passed = all(|| own.try_recv().ok());
        let words: Vec<&Value> = passed.iter().map(|message| &message["word"]).collect();
        assert_eq!(words, ["back", "reload", "done"]);
        assert!(passed.iter().all(|message| message["type"] == "page-word" && message["page"].is_null()));
        assert!(all(|| others.try_recv().ok()).is_empty());
        let everyone = all(|| told.try_recv().ok());
        assert_eq!(everyone.len(), 4);
        assert!(everyone.iter().all(|message| message["type"] == "heard"), "{everyone:?}");

        // From elsewhere "done" lets go and says nothing more, and the page is sent nowhere.
        carry(&hub, "done", Word::Done, None);
        carry(&hub, "go back", Word::Back, None);
        let kinds: Vec<Value> =
            all(|| told.try_recv().ok()).into_iter().map(|message| message["type"].clone()).collect();
        assert_eq!(kinds, ["heard", "heard", "problem"]);
        assert!(all(|| own.try_recv().ok()).is_empty());
    }

    #[tokio::test]
    async fn words_that_were_carried_out_are_done_once_and_for_a_moment() {
        let (hub, _told) = canvas();
        assert!(!acted(&hub, "Hide the pages."));
        // Typed words and words from elsewhere never reach the assistant a second time, so they are not remembered.
        assert!(heard(&hub, "hide the pages", None) && !acted(&hub, "Hide the pages."));
        assert!(heard_live(&hub, "hide the pages", None));
        // The live voice passes on what it heard in its own writing.
        assert!(acted(&hub, "Hide the pages."));
        assert!(!acted(&hub, "Hide the pages."));
        // Words for the assistant were never carried out.
        assert!(!heard_live(&hub, "done", None) && !acted(&hub, "done"));

        let (memory, start) = (Heard::default(), Instant::now());
        memory.remember("done".into(), start);
        memory.remember("done".into(), start);
        assert!(memory.recall("done", start) && !memory.recall("go back", start));
        assert!(!memory.recall("done", start + REMEMBERED), "it is forgotten after a moment");
    }
}
