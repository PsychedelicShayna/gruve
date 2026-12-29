//! Groups of canvases: a name for some of the library's documents, so that Home and the switcher can show them
//! together. An experiment, off unless the canvas is started with `--groups`.
//!
//! A group is a list of document ids. A document can be in any number of groups, and a group changes no document.
//! All of them are kept in one file inside the library's folder. Its name is nothing a document can be called, so the
//! library never lists it, and two canvases that run beside one library change it one after the other.

use std::fs::{File, Permissions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::assistant::Page;
use crate::hub::{self, Hub};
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

/// What the file holds. Anything else in it is something this version does not know, and is kept as it is.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Kept {
    version: u32,
    groups: Vec<Group>,
    #[serde(flatten)]
    more: serde_json::Map<String, Value>,
}

/// Reads the file. A missing one is no groups. One that is there and is not understood is a problem, so that nobody
/// takes it for empty and writes over it: half a file, another format, or one from a later version.
fn read(file: &Path) -> Result<Kept, Problem> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Kept { version: VERSION, ..Kept::default() }),
        Err(error) => return Err(Problem::Broken(error.to_string())),
    };
    let kept: Kept = serde_json::from_str(&text).map_err(|error| Problem::Broken(error.to_string()))?;
    if kept.version != VERSION {
        return Err(Problem::Broken(format!(
            "it is of version {}, and this canvas knows version {VERSION}",
            kept.version
        )));
    }
    Ok(kept)
}

/// Writes beside the file and renames, so that a crash leaves the old or the new groups and never half of them. The
/// names of a person's canvases are in it, so it is its owner's alone.
fn write(file: &Path, kept: &Kept) -> std::io::Result<()> {
    let partial = hub::with_suffix(file, ".partial");
    let mode = std::fs::metadata(file).map_or(0o600, |file| file.permissions().mode() & 0o777);
    let mut new = File::options().create(true).truncate(true).write(true).mode(0o600).open(&partial)?;
    new.set_permissions(Permissions::from_mode(mode))?;
    new.write_all(serde_json::to_string(kept)?.as_bytes())?;
    new.sync_all()?;
    std::fs::rename(&partial, file)?;
    // The new name is an entry in the folder, which is written on its own.
    let folder = file.parent().filter(|folder| !folder.as_os_str().is_empty()).unwrap_or(Path::new("."));
    File::open(folder)?.sync_all()
}

/// A name as it is kept: without what cannot be seen, and of a length that fits a chip.
fn name(asked: &str) -> Result<String, Problem> {
    let name: String = asked.chars().filter(|c| !c.is_control()).collect();
    let name = name.trim();
    if words(name).is_empty() {
        return Err(Problem::Name("A canvas group needs a name with a letter or a digit in it.".into()));
    }
    if name.chars().count() > MAX_NAME {
        return Err(Problem::Name(format!("The name of a canvas group has at most {MAX_NAME} characters.")));
    }
    Ok(name.to_owned())
}

/// Where the group with this id, or else with this name, is among them.
fn position(groups: &[Group], id_or_name: &str) -> Result<usize, Problem> {
    let asked = words(id_or_name);
    let by_id = groups.iter().position(|group| group.id == id_or_name);
    let found = by_id.or_else(|| groups.iter().position(|group| words(&group.name) == asked));
    found.ok_or_else(|| Problem::NoGroup(id_or_name.to_owned()))
}

/// Refuses a name that another group has, compared as lower-case words. `but` is the group that is being renamed.
fn free(groups: &[Group], name: &str, but: Option<usize>) -> Result<(), Problem> {
    let asked = words(name);
    let taken = groups.iter().enumerate().find(|(at, group)| Some(*at) != but && words(&group.name) == asked);
    taken.map_or(Ok(()), |(_, group)| Err(Problem::Taken(group.name.clone())))
}

/// An id no group has: `g-` and the time in milliseconds in base 36, and the next one if that is taken.
fn fresh(groups: &[Group]) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64);
    let mut ids = (now..).map(|n| format!("g-{}", base36(n)));
    ids.find(|id| groups.iter().all(|group| &group.id != id)).unwrap_or_default()
}

fn base36(mut n: u64) -> String {
    let mut digits = Vec::new();
    while n > 0 || digits.is_empty() {
        digits.push(char::from_digit((n % 36) as u32, 36).unwrap_or('0'));
        n /= 36;
    }
    digits.iter().rev().collect()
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
        let Some(file) = &self.file else { return Ok(vec![]) };
        // No lock for this: a change replaces the file in one step, so what is read is whole, before or after it.
        let mut groups = read(file)?.groups;
        self.rename(&mut groups, true);
        Ok(self.listed(groups))
    }

    /// The main canvas is `main` to every canvas that runs, and two that were started on different files share one
    /// folder and one file of groups. So the file says which main it means, as `main:` and the name of its file,
    /// which is nothing a canvas can be called. `read` turns what was read into the ids of this canvas, and the main
    /// of another canvas stays as it is written: no canvas here, and kept. Without `read` it is turned back.
    fn rename(&self, groups: &mut [Group], read: bool) {
        let file = self.hub.library().path(crate::library::MAIN);
        let Some(name) = file.as_deref().and_then(Path::file_name).and_then(|name| name.to_str()) else { return };
        let (here, kept) = (crate::library::MAIN.to_owned(), format!("{}:{name}", crate::library::MAIN));
        let (from, to) = if read { (kept, here) } else { (here, kept) };
        let canvases = groups.iter_mut().flat_map(|group| &mut group.canvases);
        canvases.filter(|canvas| **canvas == from).for_each(|canvas| canvas.clone_from(&to));
    }

    /// The groups without the canvases that are gone.
    fn listed(&self, mut groups: Vec<Group>) -> Vec<Group> {
        let ids = self.hub.library().ids(self.hub);
        for group in &mut groups {
            group.canvases.retain(|canvas| ids.contains(canvas));
        }
        groups
    }

    /// Refuses a canvas the library does not list.
    fn known(&self, canvas: &str) -> Result<(), Problem> {
        let listed = self.hub.library().ids(self.hub).iter().any(|id| id == canvas);
        if listed { Ok(()) } else { Err(Problem::NoCanvas(canvas.to_owned())) }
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
        /// Changes in this canvas wait for each other here, so that the file's lock is only ever waited for by
        /// another canvas, which gives up after a moment.
        static ONE: Mutex<()> = Mutex::new(());
        let Some(file) = &self.file else { return Err(Problem::Unsaved) };
        let _one = ONE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let _lock = hub::lock(file).map_err(|error| Problem::Unkept(format!("{error:#}")))?;
        let mut kept = read(file)?;
        self.rename(&mut kept.groups, true);
        let groups = &mut kept.groups;
        // Which group it was about, whether anything is different now, and the id of a group that was made.
        let (about, changed, made) = match change {
            Change::Create { name: asked, canvas } => {
                let name = name(&asked)?;
                free(groups, &name, None)?;
                if groups.len() >= MAX_GROUPS {
                    return Err(Problem::Full(format!(
                        "There are {MAX_GROUPS} canvas groups, and that is as many as there can be."
                    )));
                }
                canvas.as_deref().map_or(Ok(()), |canvas| self.known(canvas))?;
                let id = fresh(groups);
                groups.push(Group { id: id.clone(), name, canvases: canvas.into_iter().collect() });
                (Some(groups.len() - 1), true, Some(id))
            }
            Change::Rename { group, name: asked } => {
                let at = position(groups, &group)?;
                let name = name(&asked)?;
                free(groups, &name, Some(at))?;
                let changed = groups[at].name != name;
                groups[at].name = name;
                (Some(at), changed, None)
            }
            Change::Delete { group } => {
                let at = position(groups, &group)?;
                groups.remove(at);
                (None, true, None)
            }
            Change::Add { group, canvas } => {
                let at = position(groups, &group)?;
                self.known(&canvas)?;
                let there = groups[at].canvases.contains(&canvas);
                if !there && groups[at].canvases.len() >= MAX_MEMBERS {
                    let name = &groups[at].name;
                    return Err(Problem::Full(format!(
                        "\u{201c}{name}\u{201d} has {MAX_MEMBERS} canvases, and that is as many as a group can have."
                    )));
                }
                if !there {
                    groups[at].canvases.push(canvas);
                }
                (Some(at), !there, None)
            }
            // A canvas that is gone can be taken out too, so the library is not asked. The main of another file is
            // written as no canvas can be called, and is nobody's to take out by that spelling.
            Change::Remove { group, canvas } => {
                let at = position(groups, &group)?;
                if canvas.contains(':') {
                    return Err(Problem::NoCanvas(canvas));
                }
                let before = groups[at].canvases.len();
                groups[at].canvases.retain(|id| id != &canvas);
                (Some(at), groups[at].canvases.len() != before, None)
            }
        };
        if changed {
            self.rename(&mut kept.groups, false);
            write(file, &kept).map_err(|error| Problem::Unkept(format!("writing {}: {error}", file.display())))?;
            self.rename(&mut kept.groups, true);
            let mut message = json!({"type": "groups", "changed": true});
            if let Some(made) = made {
                message["made"] = json!(made);
            }
            self.hub.tell(message);
        }
        let groups = self.listed(kept.groups);
        let group = about.and_then(|at| groups.get(at).cloned());
        Ok(Done { groups, group })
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
/// reads what came of it: `{"type":"groups","note":"…"}` when it was done, a `problem` when it was not. That line is
/// for the `window` the words came from, and for every window if they came from none; that the groups changed is
/// told to all of them either way.
pub fn at_once(hub: &Hub, ask: Ask, text: &str, window: Option<&Page>) {
    let done = said(hub, ask, text);
    let line = match done {
        Ok(note) => json!({"type": "groups", "note": note}),
        Err(problem) => json!({"type": "problem", "text": problem}),
    };
    crate::windows::tell(hub, line, window);
}

/// Carries a sentence out and gives the line that says what came of it, or why nothing did.
fn said(hub: &Hub, ask: Ask, text: &str) -> Result<String, String> {
    let groups = Groups::at(hub).ok_or("Canvas groups are switched off.")?;
    let name = named(text, ask).ok_or("That names no canvas group.")?;
    let change = match ask {
        Ask::Add => Change::Add { group: name, canvas: hub.doc().0 },
        Ask::New => Change::Create { name, canvas: None },
    };
    let group = groups.change(change).map_err(|problem| problem.text())?.group;
    let name = group.map(|group| group.name).unwrap_or_default();
    Ok(match ask {
        Ask::Add => {
            let stage = hub.stage();
            let title = Some(crate::library::title(&stage)).filter(|title| *title != "Untitled");
            format!("{} is in {name} now", title.unwrap_or("This canvas"))
        }
        Ask::New => format!("Canvas group \u{201c}{name}\u{201d} is there"),
    })
}

/// `GET /groups` and `POST /groups` with one `Change` as JSON. While the experiment is off they answer what a
/// path without a route answers: `404` and `405`.
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/groups", get(told).post(change))
}

async fn told(State(app): State<Arc<App>>) -> Response {
    match Groups::at(&app.hub) {
        Some(groups) => Json(groups.told()).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// The body is read here and not by the framework, so that what is no change gets one status and plain words.
async fn change(State(app): State<Arc<App>>, body: String) -> Response {
    // With the experiment off the answer is the one every unknown path gives to a POST: the pages are only read.
    let Some(groups) = Groups::at(&app.hub) else {
        return (StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "GET,HEAD")]).into_response();
    };
    let change = match serde_json::from_str::<Change>(&body) {
        Ok(change) => change,
        Err(error) => {
            let text = format!("That is no change to the canvas groups: {error}");
            return (StatusCode::UNPROCESSABLE_ENTITY, text).into_response();
        }
    };
    match groups.change(change) {
        Ok(_) => Json(groups.told()).into_response(),
        Err(problem) => (problem.status(), problem.text()).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Library;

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

    /// A folder of its own for one test, and the main file in it.
    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("gruve-canvas-groups-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        folder.join("canvas.json")
    }

    /// A canvas with the experiment on. It has a surface, so that its file is there.
    fn start(main: &Path) -> Hub {
        let library = Arc::new(Library::beside(Some(main.to_owned())).unwrap().grouped(true));
        let opened = library.resume().unwrap();
        let hub = Hub::with(library, opened);
        hub.edit(&board("Sign-up")).unwrap();
        hub
    }

    fn board(title: &str) -> Vec<Value> {
        vec![
            json!({"op": "open", "surface": "s", "module": "board", "title": title}),
            json!({"kind": "note", "id": "a", "text": "Form"}),
        ]
    }

    fn kept(main: &Path) -> PathBuf {
        main.with_file_name("canvases").join(FILE)
    }

    fn done(main: &Path) {
        std::fs::remove_dir_all(main.parent().unwrap()).unwrap();
    }

    fn create(hub: &Hub, name: &str) -> Group {
        let change = Change::Create { name: name.into(), canvas: None };
        Groups::at(hub).unwrap().change(change).unwrap().group.unwrap()
    }

    /// Name and canvases of every group, read anew.
    fn shown(hub: &Hub) -> Vec<(String, Vec<String>)> {
        let groups = Groups::at(hub).unwrap().list().unwrap();
        groups.into_iter().map(|group| (group.name, group.canvases)).collect()
    }

    fn told(pages: &mut tokio::sync::broadcast::Receiver<Arc<str>>) -> Vec<Value> {
        std::iter::from_fn(|| pages.try_recv().ok()).map(|text| serde_json::from_str(&text).unwrap()).collect()
    }

    #[test]
    fn every_change_is_kept_and_told_to_the_pages() {
        let main = scratch("changes");
        let hub = start(&main);
        let groups = Groups::at(&hub).unwrap();
        assert!(groups.saves());
        // A missing file is no groups, and asking makes none.
        assert_eq!(groups.list(), Ok(vec![]));
        assert!(!kept(&main).exists());
        let (_, mut pages) = hub.watch();

        let made =
            groups.change(Change::Create { name: "  Budget\u{7} ".into(), canvas: Some("main".into()) }).unwrap();
        let budget = made.group.unwrap();
        assert!(budget.id.starts_with("g-") && budget.id.len() > 2, "{}", budget.id);
        assert_eq!((budget.name.as_str(), &budget.canvases), ("Budget", &vec!["main".to_owned()]));
        assert_eq!(made.groups, std::slice::from_ref(&budget));
        assert_eq!(told(&mut pages), [json!({"type": "groups", "changed": true, "made": budget.id})]);
        let travel = create(&hub, "Travel");
        assert_ne!(travel.id, budget.id);
        assert_eq!(shown(&hub), [("Budget".into(), vec!["main".to_owned()]), ("Travel".into(), vec![])]);
        told(&mut pages);

        // A group is meant by its id or by its name, however that is written.
        let add = |group: &str| Change::Add { group: group.into(), canvas: "main".into() };
        let added = groups.change(add("travel")).unwrap();
        assert_eq!(added.group.unwrap().canvases, ["main"]);
        assert_eq!(told(&mut pages), [json!({"type": "groups", "changed": true})]);
        // Twice is no mistake, and nothing new to tell.
        assert_eq!(groups.change(add(&travel.id)).unwrap().groups.len(), 2);
        assert_eq!(told(&mut pages), [] as [Value; 0]);
        assert!(groups.list().unwrap().iter().all(|group| group.canvases == ["main"]));

        let remove = Change::Remove { group: "BUDGET".into(), canvas: "main".into() };
        assert_eq!(groups.change(remove.clone()).unwrap().group.unwrap().canvases, [] as [&str; 0]);
        assert!(groups.change(remove).is_ok());
        assert_eq!(shown(&hub), [("Budget".into(), vec![]), ("Travel".into(), vec!["main".to_owned()])]);

        let renamed = groups.change(Change::Rename { group: budget.id.clone(), name: "Plans".into() }).unwrap();
        assert_eq!(renamed.group.map(|group| (group.id, group.name)), Some((budget.id.clone(), "Plans".into())));
        assert_eq!(groups.find("plans").map(|group| group.id), Some(budget.id.clone()));
        assert_eq!(groups.find("Budget"), None);

        let deleted = groups.change(Change::Delete { group: "Plans".into() }).unwrap();
        assert_eq!((deleted.group, deleted.groups.len()), (None, 1));
        assert_eq!(shown(&hub), [("Travel".into(), vec!["main".to_owned()])]);
        // The canvas of a group that is gone is as it was.
        assert_eq!(hub.library().ids(&hub), ["main"]);

        // Another canvas that is started beside the same library finds them.
        drop(hub);
        let hub = start(&main);
        assert_eq!(shown(&hub), [("Travel".into(), vec!["main".to_owned()])]);
        let told = Groups::at(&hub).unwrap().told();
        assert_eq!(
            told,
            json!({"save": true, "problem": null, "groups": [{"id": travel.id, "name": "Travel", "canvases": ["main"]}]})
        );
        // Written for its owner alone, and nothing is left beside it.
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(kept(&main)).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(!kept(&main).with_file_name(format!("{FILE}.partial")).exists());
        done(&main);
    }

    #[test]
    fn what_cannot_be_is_refused_and_nothing_is_written() {
        let main = scratch("refusals");
        let hub = start(&main);
        let groups = Groups::at(&hub).unwrap();
        create(&hub, "Travel Plans");
        let before = std::fs::read_to_string(kept(&main)).unwrap();
        let (_, mut pages) = hub.watch();
        let new = |name: &str| groups.change(Change::Create { name: name.into(), canvas: None });

        // A name is the same whatever its case and whatever stands between its words.
        for name in ["travel plans", "TRAVEL  PLANS", " Travel-plans. "] {
            assert!(matches!(new(name), Err(Problem::Taken(_))), "{name}");
        }
        for name in ["", "   ", "\u{1}\n", "...", &"a".repeat(MAX_NAME + 1)] {
            assert!(matches!(new(name), Err(Problem::Name(_))), "{name:?}");
        }
        let rename = |name: &str| groups.change(Change::Rename { group: "Travel Plans".into(), name: name.into() });
        assert!(matches!(rename(""), Err(Problem::Name(_))));
        let missing = "Budget".to_owned();
        assert_eq!(groups.change(Change::Delete { group: missing.clone() }), Err(Problem::NoGroup(missing.clone())));
        let add = |group: &str, canvas: &str| groups.change(Change::Add { group: group.into(), canvas: canvas.into() });
        assert_eq!(add("Budget", "main"), Err(Problem::NoGroup(missing)));
        // Only what the library lists is a canvas: no other id, no path, and not the file of the groups.
        for canvas in ["m8x2k1", "../canvas", "_groups", ""] {
            assert_eq!(add("Travel Plans", canvas), Err(Problem::NoCanvas(canvas.into())), "{canvas}");
        }
        let with = Change::Create { name: "Budget".into(), canvas: Some("m8x2k1".into()) };
        assert_eq!(groups.change(with), Err(Problem::NoCanvas("m8x2k1".into())));
        assert_eq!(std::fs::read_to_string(kept(&main)).unwrap(), before);
        assert_eq!(told(&mut pages), [] as [Value; 0]);

        // A group may get its own name again, written another way.
        assert_eq!(rename("travel plans").unwrap().group.unwrap().name, "travel plans");
        // As many groups as there may be, and not one more.
        for n in 1..MAX_GROUPS {
            new(&format!("Group {n}")).unwrap();
        }
        assert!(matches!(new("One more"), Err(Problem::Full(_))));
        assert_eq!(groups.list().unwrap().len(), MAX_GROUPS);
        done(&main);
    }

    #[test]
    fn a_group_takes_no_more_canvases_than_it_may() {
        let main = scratch("members");
        let hub = start(&main);
        let group = create(&hub, "Budget");
        let members: Vec<String> = (0..MAX_MEMBERS).map(|n| format!("c{n}")).collect();
        let file = json!({"version": VERSION, "groups": [{"id": group.id, "name": "Budget", "canvases": members}]});
        std::fs::write(kept(&main), file.to_string()).unwrap();
        let add = Change::Add { group: "Budget".into(), canvas: "main".into() };
        assert!(matches!(Groups::at(&hub).unwrap().change(add), Err(Problem::Full(_))));
        done(&main);
    }

    #[test]
    fn a_canvas_that_is_gone_is_left_out_and_stays_in_the_file() {
        let main = scratch("gone");
        let hub = start(&main);
        hub.library().create(&hub).unwrap();
        hub.edit(&board("Travel")).unwrap();
        let other = hub.doc().0;
        let groups = Groups::at(&hub).unwrap();
        let group = create(&hub, "Budget");
        for canvas in [other.as_str(), "main"] {
            groups.change(Change::Add { group: group.id.clone(), canvas: canvas.into() }).unwrap();
        }
        assert_eq!(shown(&hub), [("Budget".into(), vec![other.clone(), "main".to_owned()])]);
        // The file of the groups is no canvas, in no list.
        let listed = hub.library().read(&hub);
        let ids: Vec<&str> = listed["canvases"].as_array().unwrap().iter().filter_map(|c| c["id"].as_str()).collect();
        assert_eq!(ids.len(), 2, "{ids:?}");
        assert!(ids.contains(&"main") && ids.contains(&other.as_str()));
        assert_eq!(hub.library().ids(&hub).len(), 2);

        hub.library().open(&hub, "main").unwrap();
        std::fs::remove_file(main.with_file_name("canvases").join(format!("{other}.json"))).unwrap();
        assert_eq!(shown(&hub), [("Budget".into(), vec!["main".to_owned()])]);
        assert!(groups.list().unwrap().iter().all(|group| !group.canvases.contains(&other)));
        // Another change does not forget it either, so it is back in its group if its file comes back.
        let done_ = groups.change(Change::Rename { group: group.id.clone(), name: "Plans".into() }).unwrap();
        assert_eq!(done_.group.unwrap().canvases, ["main"]);
        let file: Value = serde_json::from_str(&std::fs::read_to_string(kept(&main)).unwrap()).unwrap();
        assert_eq!(file["groups"][0]["canvases"], json!([other, "main:canvas.json"]));
        assert_eq!(file["version"], json!(VERSION));
        // What is gone can still be taken out.
        groups.change(Change::Remove { group: group.id, canvas: other }).unwrap();
        let file: Value = serde_json::from_str(&std::fs::read_to_string(kept(&main)).unwrap()).unwrap();
        assert_eq!(file["groups"][0]["canvases"], json!(["main:canvas.json"]));
        done(&main);
    }

    #[test]
    fn the_main_canvas_of_one_file_is_not_that_of_another_file_beside_it() {
        let main = scratch("mains");
        let hub = start(&main);
        let group = create(&hub, "Budget");
        let add = |hub: &Hub| {
            let change = Change::Add { group: group.id.clone(), canvas: "main".into() };
            Groups::at(hub).unwrap().change(change).unwrap();
        };
        add(&hub);
        assert_eq!(shown(&hub), [("Budget".into(), vec!["main".to_owned()])]);
        // A canvas started on another file in the same folder shares the groups, and its main is in none of them.
        let other = start(&main.with_file_name("work.json"));
        assert_eq!(shown(&other), [("Budget".into(), vec![])]);
        add(&other);
        assert_eq!(shown(&other), [("Budget".into(), vec!["main".to_owned()])]);
        // Taking it out there leaves the first one in.
        let remove = Change::Remove { group: group.id.clone(), canvas: "main".into() };
        Groups::at(&other).unwrap().change(remove).unwrap();
        assert_eq!(shown(&other), [("Budget".into(), vec![])]);
        assert_eq!(shown(&hub), [("Budget".into(), vec!["main".to_owned()])]);
        // Nor by the way it is written in the file.
        let written = Change::Remove { group: group.id.clone(), canvas: "main:canvas.json".into() };
        assert_eq!(Groups::at(&other).unwrap().change(written), Err(Problem::NoCanvas("main:canvas.json".into())));
        assert_eq!(shown(&hub), [("Budget".into(), vec!["main".to_owned()])]);
        done(&main);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_never_written() {
        let main = scratch("broken");
        let hub = start(&main);
        let groups = Groups::at(&hub).unwrap();
        create(&hub, "Budget");
        let newer = json!({"version": VERSION + 1, "groups": [], "shelves": ["kept"]}).to_string();
        for broken in ["{\"version\":1,\"groups\":[{\"id\":\"g-1\",\"na", "[]", "", newer.as_str()] {
            std::fs::write(kept(&main), broken).unwrap();
            assert!(matches!(groups.list(), Err(Problem::Broken(_))), "{broken}");
            let told = groups.told();
            assert_eq!((&told["save"], &told["groups"]), (&json!(true), &json!([])), "{broken}");
            assert!(told["problem"].as_str().is_some_and(|text| !text.is_empty()), "{broken}");
            for change in [
                Change::Create { name: "Travel".into(), canvas: None },
                Change::Delete { group: "Budget".into() },
                Change::Add { group: "Budget".into(), canvas: "main".into() },
            ] {
                let refused = groups.change(change);
                assert!(matches!(refused, Err(Problem::Broken(_))), "{broken}: {refused:?}");
            }
            assert_eq!(groups.find("Budget"), None);
            assert_eq!(std::fs::read_to_string(kept(&main)).unwrap(), broken);
        }
        done(&main);
    }

    #[test]
    fn a_canvas_that_saves_nothing_keeps_no_groups() {
        let library = Arc::new(Library::beside(None).unwrap().grouped(true));
        let opened = library.main().unwrap();
        let hub = Hub::with(library, opened);
        let groups = Groups::at(&hub).unwrap();
        assert!(!groups.saves());
        assert_eq!(groups.list(), Ok(vec![]));
        assert_eq!(groups.told(), json!({"save": false, "problem": null, "groups": []}));
        let (_, mut pages) = hub.watch();
        assert_eq!(groups.change(Change::Create { name: "Budget".into(), canvas: None }), Err(Problem::Unsaved));
        assert_eq!(told(&mut pages), [] as [Value; 0]);
    }

    #[test]
    fn changes_made_at_the_same_time_are_all_kept() {
        let main = scratch("together");
        let hub = start(&main);
        std::thread::scope(|threads| {
            for side in ["Budget", "Travel"] {
                let hub = &hub;
                threads.spawn(move || {
                    let groups = Groups::at(hub).unwrap();
                    for n in 0..8 {
                        let made = groups.change(Change::Create { name: format!("{side} {n}"), canvas: None }).unwrap();
                        let group = made.group.unwrap().id;
                        groups.change(Change::Add { group, canvas: "main".into() }).unwrap();
                    }
                });
            }
        });
        let groups = Groups::at(&hub).unwrap().list().unwrap();
        assert_eq!(groups.len(), 16);
        assert!(groups.iter().all(|group| group.canvases == ["main"]));
        let mut ids: Vec<&str> = groups.iter().map(|group| group.id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 16);
        done(&main);
    }

    #[test]
    fn a_change_waits_for_another_canvas_and_gives_up_without_writing() {
        let main = scratch("held");
        let hub = start(&main);
        let groups = Groups::at(&hub).unwrap();
        create(&hub, "Budget");
        let before = std::fs::read_to_string(kept(&main)).unwrap();
        // Another canvas beside the same library is in the middle of its own change.
        let held = hub::lock(&kept(&main)).unwrap();
        let refused = groups.change(Change::Create { name: "Travel".into(), canvas: None });
        assert!(matches!(refused, Err(Problem::Unkept(_))), "{refused:?}");
        assert_eq!(std::fs::read_to_string(kept(&main)).unwrap(), before);
        // Reading does not wait for it.
        assert_eq!(shown(&hub), [("Budget".into(), vec![])]);
        drop(held);
        create(&hub, "Travel");
        assert_eq!(shown(&hub).len(), 2);
        done(&main);
    }

    #[test]
    fn a_sentence_is_done_at_once_and_says_what_came_of_it() {
        let main = scratch("sentences");
        let hub = start(&main);
        let (_, mut pages) = hub.watch();
        let say = |text: &str, pages: &mut tokio::sync::broadcast::Receiver<Arc<str>>| {
            let split = words(text);
            let ask = asked(&split.iter().map(String::as_str).collect::<Vec<_>>()).expect(text);
            at_once(&hub, ask, text, None);
            told(pages)
        };
        let made = say("New canvas group Travel Plans.", &mut pages);
        let id = Groups::at(&hub).unwrap().find("travel plans").unwrap().id;
        assert_eq!(
            made,
            [
                json!({"type": "groups", "changed": true, "made": id}),
                json!({"type": "groups", "note": "Canvas group \u{201c}Travel Plans\u{201d} is there"}),
            ]
        );
        // A new group has nothing in it.
        assert_eq!(shown(&hub), [("Travel Plans".into(), vec![])]);
        let added = say("add this canvas to group travel plans, please", &mut pages);
        assert_eq!(
            added,
            [
                json!({"type": "groups", "changed": true}),
                json!({"type": "groups", "note": "Sign-up is in Travel Plans now"}),
            ]
        );
        assert_eq!(shown(&hub), [("Travel Plans".into(), vec!["main".to_owned()])]);

        // What cannot be done is said, and nothing changes.
        let refused = say("Add this canvas to group Budget.", &mut pages);
        assert_eq!(refused, [json!({"type": "problem", "text": "There is no canvas group \u{201c}Budget\u{201d}."})]);
        let refused = say("new canvas group TRAVEL plans", &mut pages);
        assert_eq!(refused.len(), 1, "{refused:?}");
        assert_eq!(refused[0]["type"], "problem");
        assert_eq!(shown(&hub), [("Travel Plans".into(), vec!["main".to_owned()])]);
        done(&main);
    }

    #[test]
    fn what_came_of_a_sentence_is_told_to_the_window_it_was_said_in() {
        let main = scratch("sentence-window");
        let hub = start(&main);
        let (_, mut pages) = hub.watch();
        let ((one, mut mine), (_other, mut others)) = (Page::new(), Page::new());
        let own = |own: &mut tokio::sync::mpsc::Receiver<Arc<str>>| -> Vec<Value> {
            std::iter::from_fn(|| own.try_recv().ok()).map(|text| serde_json::from_str(&text).unwrap()).collect()
        };
        at_once(&hub, Ask::New, "New canvas group Travel.", Some(&one));
        // That there is a group more is for every window. The line about it is for the one that asked.
        assert_eq!(told(&mut pages).len(), 1);
        assert_eq!(own(&mut mine), [json!({"type": "groups", "note": "Canvas group \u{201c}Travel\u{201d} is there"})]);
        at_once(&hub, Ask::Add, "Add this canvas to group Budget.", Some(&one));
        assert_eq!(own(&mut mine).len(), 1);
        assert!(told(&mut pages).is_empty() && own(&mut others).is_empty());
        done(&main);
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
