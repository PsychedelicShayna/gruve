//! Groups of canvases: a name for some of the library's documents, so that Home and the switcher can show them
//! together. An experiment, off unless the canvas is started with `--groups`.
//!
//! A group is a list of document ids. A document can be in any number of groups, and a group changes no document.
//! All of them are kept in one file inside the library's folder. Its name is nothing a document can be called, so the
//! library never lists it, and two canvases that run beside one library change it one after the other.
#![allow(dead_code, reason = "skeleton: the store, the tools and the pages are built in parts")]

use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::hub::Hub;
use crate::server::App;

/// The file inside the library's folder. An id of a document has no `_`, so this is never one of them.
pub const FILE: &str = "_groups.json";
/// The format this version writes.
pub const VERSION: u32 = 1;
pub const MAX_GROUPS: usize = 40;
/// Canvases in one group.
pub const MAX_MEMBERS: usize = 200;
/// Characters in a name.
pub const MAX_NAME: usize = 40;
/// Words in a name that is spoken.
pub const MAX_WORDS: usize = 4;

/// The order of the canvases is the order they were added in, and it is the order shown.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Group {
    /// `g-` and a time in base 36. It stays when the group is renamed.
    pub id: String,
    pub name: String,
    pub canvases: Vec<String>,
}

/// One change, as a page or a tool asks for it. `group` is an id or a name, compared as lower-case words.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "do", rename_all = "lowercase")]
pub enum Change {
    /// A new group, at the end. With `canvas`, that one is in it from the start.
    Create {
        name: String,
        #[serde(default)]
        canvas: Option<String>,
    },
    Rename {
        group: String,
        name: String,
    },
    /// Takes the group away and leaves every canvas as it is.
    Delete {
        group: String,
    },
    Add {
        group: String,
        canvas: String,
    },
    Remove {
        group: String,
        canvas: String,
    },
}

/// Why a change was not made. Nothing was written then.
#[derive(Clone, Debug, PartialEq)]
pub enum Problem {
    /// There is no such group. With what was asked for.
    NoGroup(String),
    /// The library lists no such canvas.
    NoCanvas(String),
    /// Another group has that name already.
    Taken(String),
    /// Empty, too long, or nothing a person could read.
    Name(String),
    /// As many groups, or as many canvases in the group, as there may be.
    Full(String),
    /// Nothing is saved (`--no-file`), so there are no groups.
    Unsaved,
    /// The file is there and cannot be read. It is left as it is.
    Broken(String),
    /// It could not be written, or another canvas held it for too long.
    Unkept(String),
}

impl Problem {
    pub fn status(&self) -> StatusCode {
        match self {
            Problem::NoGroup(_) | Problem::NoCanvas(_) => StatusCode::NOT_FOUND,
            Problem::Taken(_) | Problem::Unsaved | Problem::Broken(_) | Problem::Unkept(_) => StatusCode::CONFLICT,
            Problem::Name(_) | Problem::Full(_) => StatusCode::UNPROCESSABLE_ENTITY,
        }
    }

    /// A sentence for the person, and for the assistant.
    pub fn text(&self) -> String {
        match self {
            Problem::NoGroup(asked) => format!("There is no canvas group \u{201c}{asked}\u{201d}."),
            Problem::NoCanvas(asked) => format!("There is no canvas `{asked}`."),
            Problem::Taken(name) => format!("There is a canvas group \u{201c}{name}\u{201d} already."),
            Problem::Name(why) | Problem::Full(why) => why.clone(),
            Problem::Unsaved => "This canvas saves nothing, so it keeps no groups.".into(),
            Problem::Broken(why) => format!("The groups cannot be read, so they are left as they are: {why}"),
            Problem::Unkept(why) => format!("The groups could not be saved: {why}"),
        }
    }
}

/// What came of a change.
#[derive(Clone, Debug, PartialEq)]
pub struct Done {
    /// All groups as they are now, without the canvases that are gone.
    pub groups: Vec<Group>,
    /// The group the change was about, as it is now. `None` after a delete.
    pub group: Option<Group>,
}

/// The groups of the library a hub belongs to. It keeps nothing in memory: every call reads the file.
pub struct Groups<'a> {
    hub: &'a Hub,
    /// Where they are kept. `None` if nothing is saved.
    file: Option<PathBuf>,
}

/// Whether the experiment is on for this canvas.
pub fn on(hub: &Hub) -> bool {
    hub.library().is_grouped()
}

/// Takes `--groups` out of the command line. An experiment is no setting: it holds for this run and is not kept.
pub fn flag(args: &mut Vec<String>) -> bool {
    let before = args.len();
    args.retain(|arg| arg != "--groups");
    args.len() != before
}

impl<'a> Groups<'a> {
    /// `None` while the experiment is off. With it on and nothing saved, there are no groups and none can be made.
    pub fn at(hub: &'a Hub) -> Option<Self> {
        on(hub).then(|| Self { hub, file: hub.library().folder().map(|folder| folder.join(FILE)) })
    }

    /// Whether groups can be kept at all.
    pub fn saves(&self) -> bool {
        self.file.is_some()
    }

    /// Every group in the order shown. A canvas that the library no longer lists is left out, and stays in the file.
    /// A missing file is no groups.
    pub fn list(&self) -> Result<Vec<Group>, Problem> {
        // skeleton (store): read the file under the lock and leave out what the library does not list.
        Ok(vec![])
    }

    /// The groups a canvas is in. None if they cannot be read.
    pub fn of(&self, canvas: &str) -> Vec<Group> {
        let groups = self.list().unwrap_or_default();
        groups.into_iter().filter(|group| group.canvases.iter().any(|id| id == canvas)).collect()
    }

    /// The group with this id, or else with this name, compared as lower-case words.
    pub fn find(&self, id_or_name: &str) -> Option<Group> {
        let asked = words(id_or_name);
        let groups = self.list().ok()?;
        let by_id = groups.iter().find(|group| group.id == id_or_name).cloned();
        by_id.or_else(|| groups.into_iter().find(|group| words(&group.name) == asked))
    }

    /// Makes one change: reads the file, changes it and writes it again, all under the file's lock. Then every page
    /// hears `{"type":"groups","changed":true}`, with `"made":"<id>"` for a new group. A refusal writes nothing, and a
    /// file that cannot be read is never written over.
    pub fn change(&self, change: Change) -> Result<Done, Problem> {
        // skeleton (store): the lock, the five changes with their refusals, the atomic write, and the message.
        let _ = (change, self.hub);
        Err(if self.saves() { Problem::Unkept("canvas groups are not built yet".into()) } else { Problem::Unsaved })
    }

    /// What `GET /groups` answers, and `POST /groups` after a change:
    /// `{"save":bool,"problem":null|"…","groups":[{"id","name","canvases":[ids]}]}`.
    pub fn told(&self) -> Value {
        let (groups, problem) = match self.list() {
            Ok(groups) => (groups, None),
            Err(problem) => (vec![], Some(problem.text())),
        };
        json!({"save": self.saves(), "problem": problem, "groups": groups})
    }
}

/// A name as it is compared: its words in lower case, as `instant::find` splits what a person says.
pub fn words(name: &str) -> Vec<String> {
    name.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_lowercase).collect()
}

/// What a person asks of the groups in a sentence. The name is not in here, because `instant::Action` is `Copy`:
/// `named` reads it from the same words when they are carried out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask {
    /// "add this canvas to group NAME": the open canvas joins a group that is there.
    Add,
    /// "new canvas group NAME": a new group with nothing in it.
    New,
}

/// What these words ask of the groups, if they are all a person said. `words` are in lower case, as `instant::find`
/// makes them. A board has groups of cards, so both sentences say `canvas`.
pub fn asked(words: &[&str]) -> Option<Ask> {
    let named = |name: &[&str]| (1..=MAX_WORDS).contains(&name.len());
    match words {
        ["add", "this", "canvas", "to", "group", name @ ..] if named(name) => Some(Ask::Add),
        ["new", "canvas", "group", name @ ..] if named(name) => Some(Ask::New),
        _ => None,
    }
}

/// The name in a sentence that `asked` took, written as the person wrote it: what follows the word "group".
pub fn named(text: &str, _ask: Ask) -> Option<String> {
    let lower = text.to_lowercase();
    // Lower case can be longer or shorter than what was written, and then the place found is not a place in `text`.
    let after = lower.find("group").map(|at| at + "group".len()).filter(|_| lower.len() == text.len())?;
    let name = text.get(after..)?.trim_matches(|c: char| !c.is_alphanumeric());
    let name = name.strip_suffix("please").or(name.strip_suffix("Please")).unwrap_or(name);
    let name = name.trim_matches(|c: char| !c.is_alphanumeric());
    (!name.is_empty()).then(|| name.to_owned())
}

/// Does what was asked in a sentence, without the assistant. Only called while the experiment is on. Whoever said it
/// reads what came of it: `{"type":"groups","note":"…"}` when it was done, a `problem` when it was not.
pub fn at_once(hub: &Hub, ask: Ask, text: &str) {
    // skeleton (store): `Ask::Add` finds the group by `named` and adds `hub.doc().0`; `Ask::New` creates it.
    let _ = (ask, named(text, ask));
    hub.tell(json!({"type": "problem", "text": "Canvas groups are not built yet."}));
}

/// `GET /groups` and `POST /groups` with one `Change` as JSON. Both answer `404` while the experiment is off.
pub fn routes() -> Router<Arc<App>> {
    // skeleton (store): the two routes.
    Router::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_experiment_is_taken_out_of_the_command_line_and_is_off_without_it() {
        let mut args = ["--port", "9100", "--groups"].map(str::to_owned).to_vec();
        assert!(flag(&mut args));
        assert_eq!(args, ["--port", "9100"]);
        assert!(!flag(&mut args));
        let hub = Hub::open(None).unwrap();
        assert!(!on(&hub) && Groups::at(&hub).is_none());
    }

    #[test]
    fn a_change_is_read_from_what_a_page_sends() {
        let change: Change = serde_json::from_value(json!({"do": "create", "name": "Budget"})).unwrap();
        assert_eq!(change, Change::Create { name: "Budget".into(), canvas: None });
        let change: Change = serde_json::from_value(json!({"do": "add", "group": "g-1", "canvas": "main"})).unwrap();
        assert_eq!(change, Change::Add { group: "g-1".into(), canvas: "main".into() });
        assert!(serde_json::from_value::<Change>(json!({"do": "burn", "group": "g-1"})).is_err());
    }

    #[test]
    fn the_two_sentences_are_taken_whole_and_their_names_are_read_as_written() {
        let split = |text: &str| crate::groups::words(text);
        let ask = |text: &str| asked(&split(text).iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!(ask("Add this canvas to group Budget."), Some(Ask::Add));
        assert_eq!(ask("new canvas group Travel Plans"), Some(Ask::New));
        assert_eq!(named("New canvas group Travel Plans.", Ask::New).as_deref(), Some("Travel Plans"));
        assert_eq!(named("add this canvas to group Budget, please", Ask::Add).as_deref(), Some("Budget"));
        // What a person might say to the assistant about a board stays with the assistant.
        for words in ["new group Budget", "group these cards", "add a card to Budget", "new canvas group", "new canvas"]
        {
            assert_eq!(ask(words), None, "{words}");
        }
        assert_eq!(ask("new canvas group one two three four five"), None);
    }
}
