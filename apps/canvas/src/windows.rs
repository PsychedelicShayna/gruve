//! What belongs to one window: a word that opens or closes something on the screen acts where it was said, and a
//! number means the list that this window shows, or showed last.

use std::sync::{Mutex, MutexGuard};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::assistant::Page;
use crate::hub::Hub;
use crate::library::Ask;

/// The numbered lists of one window, as it told them.
#[derive(Debug, Default)]
pub struct Lists(Mutex<Shown>);

#[derive(Debug, Default)]
struct Shown {
    /// The numbered list that is on its screen now, if one is.
    list: Option<List>,
    /// The canvases of the list it was shown last, each with its number there. `None` before it was shown any.
    canvases: Option<Vec<(usize, String)>>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum List {
    /// All canvases. Its numbers are those of the canvases.
    Home,
    /// Surfaces and canvases in one list with numbers of its own, which only the window knows.
    Switcher,
}

/// What a window says when a numbered list comes or goes: `{"type": "listed", "list": "home", "canvases": [[1, "a"]]}`.
/// Without a `list`, none shows any more. The `canvases` are those of Home as it was shown last: they stay when it
/// closes, and a window tells them again to a new connection.
#[derive(Deserialize)]
struct Told {
    list: Option<List>,
    canvases: Option<Vec<(usize, String)>>,
}

impl Lists {
    fn shown(&self) -> MutexGuard<'_, Shown> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// A window tells which numbered list it shows. It does that by itself, so nobody used the window by it.
pub fn listed(page: &Page, message: Value) -> Result<(), String> {
    let Told { list, canvases } = serde_json::from_value(message).map_err(|e| e.to_string())?;
    let mut shown = page.lists.shown();
    shown.list = list;
    if let Some(canvases) = canvases.filter(|canvases| list == Some(List::Home) || !canvases.is_empty()) {
        shown.canvases = Some(canvases);
    }
    Ok(())
}

/// The number in a bare "open three", if that is all these words say. It is no instant word: without a list on the
/// screen it is for the assistant.
pub fn bare_open(text: &str) -> Option<usize> {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !w.eq_ignore_ascii_case("please"))
        .map(str::to_lowercase)
        .collect();
    match &words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["open", n] => match crate::library::asked(&["open", "canvas", n]) {
            Some(Ask::Open(n)) => Some(n),
            _ => None,
        },
        _ => None,
    }
}

/// Hands a bare "open three" that was not typed into the window, but heard by its microphone or sent from elsewhere,
/// to the window if it shows a numbered list: the number means a row there, and only the window knows which.
/// Returns whether it did. Otherwise the words are for the assistant, as they always were.
pub fn hand(text: &str, window: &Page) -> bool {
    if bare_open(text).is_none() || window.lists.shown().list.is_none() {
        return false;
    }
    window.tell(&json!({"type": "do", "what": "said", "text": text.trim()}));
    true
}

/// Carries out "new canvas" and "open canvas three" for the window the words came from. The number counts by the
/// list that this window was shown last, and not by one that another window asked for since. A window that never
/// showed one goes by the canvases as they are now. Opening is for every window, as a canvas is.
pub fn library(hub: &Hub, ask: Ask, text: &str, window: Option<&Page>) {
    let (Ask::Open(n), Some(window)) = (ask, window) else { return crate::library::at_once(hub, ask) };
    let (list, canvases) = {
        let shown = window.lists.shown();
        (shown.list, shown.canvases.clone())
    };
    if list == Some(List::Switcher) {
        // There the canvases are numbered after the surfaces, and the row with that number is meant.
        return window.tell(&json!({"type": "do", "what": "said", "text": text.trim()}));
    }
    let canvases = canvases.unwrap_or_else(|| {
        let now = hub.library().read(hub);
        let open = |canvas: &Value| Some((canvas["n"].as_u64()? as usize, canvas["id"].as_str()?.to_owned()));
        let all = now["canvases"].as_array().into_iter().flatten();
        all.filter(|canvas| canvas["problem"].is_null()).filter_map(open).collect()
    });
    let done = match canvases.into_iter().find(|(at, _)| *at == n) {
        Some((_, id)) => hub.library().open(hub, &id).map_err(|problem| problem.text()),
        None => Err(format!("There is no canvas {n}.")),
    };
    match done {
        // Home has done what it was there for, in every window.
        Ok(_) => hub.tell(json!({"type": "do", "what": "no-home"})),
        // Only whoever said it has to hear that it was not possible.
        Err(problem) => window.tell(&json!({"type": "problem", "text": problem})),
    }
}

/// Tells a word that a window carries out by itself to the window it came from, and to every window if it came from
/// none.
pub fn tell(hub: &Hub, word: Value, window: Option<&Page>) {
    match window {
        Some(window) => window.tell(&word),
        None => hub.tell(word),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tokio::sync::mpsc::Receiver;

    use super::*;
    use crate::assistant::at_once;

    fn told(own: &mut Receiver<Arc<str>>) -> Vec<Value> {
        std::iter::from_fn(|| own.try_recv().ok()).map(|text| serde_json::from_str(&text).unwrap()).collect()
    }

    fn whats(own: &mut Receiver<Arc<str>>) -> Vec<Value> {
        told(own).into_iter().map(|mut message| message["what"].take()).collect()
    }

    #[test]
    fn a_word_that_acts_on_a_window_acts_only_where_it_was_said() {
        let hub = Hub::open(None).unwrap();
        let ((one, mut own), (_other, mut others)) = (Page::new(), Page::new());
        let mut all = hub.watch().1;
        let mut everyone = || -> Vec<Value> {
            let messages = std::iter::from_fn(|| all.try_recv().ok());
            let messages = messages.map(|text| serde_json::from_str::<Value>(&text).unwrap());
            messages.filter(|message| message["type"] == "do").map(|mut message| message["what"].take()).collect()
        };
        for (words, what) in [
            ("home", "home"),
            ("close home", "no-home"),
            ("switcher", "switcher"),
            ("close switcher", "no-switcher"),
            ("settings", "settings"),
            ("close settings", "no-settings"),
            ("laser", "laser"),
            ("laser off", "no-laser"),
            ("connect", "connect"),
            ("numbers", "numbers"),
            ("no numbers", "no-numbers"),
            ("light", "light"),
            ("dark", "dark"),
            ("fit", "fit"),
            ("export", "export"),
            ("export svg", "export-svg"),
            ("voice on", "aloud"),
        ] {
            assert!(at_once(&hub, words, std::slice::from_ref(&one), Some(&one)), "{words}");
            assert_eq!(whats(&mut own), [json!(what)], "{words}");
            assert!(whats(&mut others).is_empty() && everyone().is_empty(), "{words}");
        }
        // Without a window of its own, a word still reaches whoever is there.
        assert!(at_once(&hub, "home", &[], None));
        assert_eq!(everyone(), [json!("home")]);
        // What changes the canvas itself is for everyone: the strokes of the laser pointer are gone in every window.
        hub.edit(&[json!({"op": "open", "surface": "s", "module": "board"})]).unwrap();
        let stroke = json!({"id": "1", "surface": "s", "color": "leaf", "zoom": 1, "points": [[0, 0]]});
        crate::laser::hear(&hub, serde_json::from_value(stroke).unwrap()).unwrap();
        assert!(at_once(&hub, "wipe the laser", std::slice::from_ref(&one), Some(&one)));
        assert!(!hub.marks.waiting(&hub.view()) && whats(&mut own).is_empty());
    }

    #[test]
    fn a_bare_number_is_handed_to_a_window_only_while_it_shows_a_numbered_list() {
        let (page, mut own) = Page::new();
        assert_eq!((bare_open("Open three, please."), bare_open("open 12")), (Some(3), Some(12)));
        for other in ["open", "open the budget", "open canvas 3", "open 3 now", "close 3", "open 0"] {
            assert_eq!(bare_open(other), None, "{other}");
        }
        assert!(!hand("open three", &page) && told(&mut own).is_empty());
        listed(&page, json!({"type": "listed", "list": "home", "canvases": [[1, "a"], [2, "b"]]})).unwrap();
        assert!(hand(" Open three. ", &page));
        assert_eq!(told(&mut own), [json!({"type": "do", "what": "said", "text": "Open three."})]);
        // Other words are never handed over, whatever is on the screen.
        assert!(!hand("open the budget", &page));
        listed(&page, json!({"type": "listed", "list": "switcher"})).unwrap();
        assert!(hand("open 2", &page));
        listed(&page, json!({"type": "listed"})).unwrap();
        assert!(!hand("open 2", &page));
        listed(&page, json!({"type": "listed", "list": "drawer"})).unwrap_err();
    }

    #[test]
    fn a_numbered_canvas_is_the_one_in_the_list_that_this_window_was_shown() {
        let folder = std::env::temp_dir().join(format!("gruve-windows-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let main = folder.join("canvas.json");
        let library = Arc::new(crate::library::Library::beside(Some(main)).unwrap());
        let hub = Hub::with(library.clone(), library.main().unwrap());
        let board = |title: &str| json!({"op": "open", "surface": "s", "module": "board", "title": title});
        hub.edit(&[board("Budget")]).unwrap();
        let first = hub.doc().0;
        let second = library.create(&hub).unwrap();
        hub.edit(&[board("Plan")]).unwrap();
        let ((one, mut own), (other, _others)) = (Page::new(), Page::new());
        // Each window was shown the canvases in another order, as when one list is older than the other.
        listed(&one, json!({"type": "listed", "list": "home", "canvases": [[1, first], [2, second]]})).unwrap();
        listed(&other, json!({"type": "listed", "list": "home", "canvases": [[1, second], [2, first]]})).unwrap();
        // And the list that was given out last, to anyone, has the open one first.
        library.list(&hub);
        assert_eq!(hub.doc().0, second);
        let open = |words: &str, window: &Page| at_once(&hub, words, std::slice::from_ref(window), Some(window));
        assert!(open("open canvas one", &one));
        assert_eq!(hub.doc().0, first);
        assert!(open("open canvas one", &other));
        assert_eq!(hub.doc().0, second);
        // The list stays the one it was shown when Home has closed.
        listed(&one, json!({"type": "listed"})).unwrap();
        assert!(open("Open canvas 1.", &one));
        assert_eq!(hub.doc().0, first);
        // A number that its list does not have opens nothing, and only this window hears of it.
        told(&mut own);
        assert!(open("open canvas 7", &one));
        assert_eq!(told(&mut own), [json!({"type": "problem", "text": "There is no canvas 7."})]);
        assert_eq!(hub.doc().0, first);
        // While it shows the switcher, the number is a row of that, which only the window knows.
        listed(&one, json!({"type": "listed", "list": "switcher"})).unwrap();
        assert!(open("open canvas 2", &one));
        assert_eq!(told(&mut own), [json!({"type": "do", "what": "said", "text": "open canvas 2"})]);
        assert_eq!(hub.doc().0, first);
        // A new connection of a window is told the list it was shown last, though Home is closed there.
        let (again, _own) = Page::new();
        listed(&again, json!({"type": "listed", "canvases": [[5, second]]})).unwrap();
        assert!(open("open canvas 5", &again));
        assert_eq!(hub.doc().0, second);
        // A window that was never shown a list goes by the canvases as they are now: the one changed last first.
        let (fresh, _own) = Page::new();
        let now = library.read(&hub);
        let last = now["canvases"][1]["id"].as_str().unwrap().to_owned();
        assert!(open("open canvas 2", &fresh));
        assert_eq!(hub.doc().0, last);
        drop(hub);
        let _ = std::fs::remove_dir_all(&folder);
    }
}
