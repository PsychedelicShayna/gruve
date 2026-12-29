//! The library: the documents a canvas can turn to. A document is what one file holds, a stage with its surfaces.
//!
//! The file a person names (`--file`) is the document `main` and stays where and as it is. Every other document is one
//! file in the folder `canvases` beside it, in the same format with its `id` added.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::anyhow;
use axum::extract::{Path as Named, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};

use crate::hub::{self, Hub};
use crate::server::App;
use crate::stage::Stage;

/// The document in the file a person named, or the only one if nothing is saved.
pub const MAIN: &str = "main";
/// A scene larger than this, as JSON, is not sent along as a preview.
const PREVIEW: usize = 200_000;

pub struct Library {
    main: Option<PathBuf>,
    /// The person named the file, so the canvas begins with that document and with no other.
    named: bool,
    /// One turn from a document to another at a time, so that none is prepared from a file another turn still changes.
    turning: Mutex<()>,
    /// Keeps a second canvas away from the same file, as long as this one runs.
    _lock: Option<File>,
    /// The documents in the order of the list that was given out last, which is what a spoken number means.
    listed: Mutex<Vec<String>>,
    /// Someone has opened or made a document since the start, so nobody needs to be asked which one they want.
    chosen: AtomicBool,
    /// groups: the experiment with groups of canvases is on for this run (`--groups`).
    grouped: bool,
}

/// A document that is ready to be shown. Whatever can go wrong with opening one has happened before this exists.
pub struct Opened {
    pub id: String,
    pub stage: Stage,
    pub file: Option<PathBuf>,
    /// Held for as long as the document is open.
    pub lock: Option<File>,
    /// The name its file gives the document, if it gives one.
    pub tag: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum Problem {
    Unknown,
    /// Another canvas has it open.
    Busy(String),
    /// This version cannot read it.
    Unreadable(String),
    /// Nothing is saved, so there is only the one document.
    Unsaved,
    /// The open document could not be saved, so it is not put away.
    Unkept(String),
}

impl Problem {
    fn status(&self) -> StatusCode {
        match self {
            Problem::Unknown => StatusCode::NOT_FOUND,
            Problem::Busy(_) | Problem::Unsaved | Problem::Unkept(_) => StatusCode::CONFLICT,
            Problem::Unreadable(_) => StatusCode::UNPROCESSABLE_ENTITY,
        }
    }

    pub fn text(&self) -> String {
        match self {
            Problem::Unknown => "There is no such canvas.".into(),
            Problem::Busy(why) => format!("That canvas is open somewhere else: {why}"),
            Problem::Unreadable(why) => format!("That canvas cannot be opened: {why}"),
            Problem::Unsaved => "This canvas saves nothing, so it cannot keep a second one.".into(),
            Problem::Unkept(why) => format!("{why}. It stays open, so that nothing of it is lost."),
        }
    }
}

/// What came of an opening that was only wanted from certain openings.
#[derive(Debug, PartialEq)]
pub enum Came {
    /// Another opening was there by then, so nothing was opened.
    Overtaken,
    /// The document was open, so there is no new opening. With its title.
    Already(String),
    /// It was opened, and this is the opening, as `Hub::turn` counts them, with the title of what was opened.
    Led(u64, String),
}

/// What a person asks of the library in a word.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask {
    /// The canvas with this number in the list.
    Open(usize),
    New,
}

/// The name of a document other than `main`. It becomes a file name, so it is nothing a path could be made of.
fn is_id(id: &str) -> bool {
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    (1..=40).contains(&id.len()) && id.chars().all(plain) && id != MAIN
}

/// What a person would call a document.
pub fn title(stage: &Stage) -> &str {
    let titles = stage.in_view().chain(&stage.surfaces).map(|surface| surface.title.as_str());
    titles.into_iter().find(|title| !title.is_empty()).unwrap_or("Untitled")
}

fn read(path: &Path) -> Result<Stage, String> {
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    Stage::load(&text)
}

fn changed(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|file| file.modified()).ok()
}

fn millis(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64)
}

fn base36(mut n: u64) -> String {
    let mut digits = Vec::new();
    while n > 0 || digits.is_empty() {
        digits.push(char::from_digit((n % 36) as u32, 36).unwrap_or('0'));
        n /= 36;
    }
    digits.iter().rev().collect()
}

impl Library {
    /// The library around the file a person named. Without a file there is one document, which is never saved.
    pub fn beside(main: Option<PathBuf>) -> anyhow::Result<Self> {
        let lock = main.as_deref().map(hub::lock).transpose()?;
        Ok(Self {
            main,
            named: false,
            turning: Mutex::default(),
            _lock: lock,
            listed: Mutex::default(),
            chosen: AtomicBool::new(false),
            grouped: false,
        })
    }

    /// The person named the file (`--file`), which is then the document to begin with, as it always was.
    pub fn named(self, named: bool) -> Self {
        Self { named, ..self }
    }

    /// groups: switches the experiment with groups of canvases on or off. It is off unless this says otherwise.
    pub fn grouped(self, grouped: bool) -> Self {
        Self { grouped, ..self }
    }

    /// groups: whether that experiment is on.
    pub(crate) fn is_grouped(&self) -> bool {
        self.grouped
    }

    /// groups (store): the ids of all documents there are, the open one too if it has no file yet. Nothing is read
    /// for this, so one that cannot be opened is among them.
    pub(crate) fn ids(&self, hub: &Hub) -> Vec<String> {
        let mut ids: Vec<String> = self.files().into_iter().map(|(id, ..)| id).collect();
        let active = hub.doc().0;
        if !ids.contains(&active) {
            ids.insert(0, active);
        }
        ids
    }

    /// groups (tools): a document that is not open, prepared and locked as for opening, to be changed in its file.
    /// The lock is held for as long as the result lives; the file a person named is locked by the library itself for
    /// as long as it runs. The open document is refused: the hub changes that one.
    pub(crate) fn closed(&self, hub: &Hub, id: &str) -> Result<Opened, Problem> {
        if self.main.is_none() {
            return Err(Problem::Unsaved);
        }
        if hub.doc().0 == id {
            return Err(Problem::Busy("it is the canvas that is open here".into()));
        }
        // A document that has no file yet is none that could be changed in its file.
        self.path(id).filter(|path| path.is_file()).ok_or(Problem::Unknown)?;
        self.prepare(id)
    }

    /// groups (tools): does something while no document is opened or made here, so that the one that is open stays
    /// the open one from the first step to the last. Nothing in `work` may open a document itself.
    pub(crate) fn steady<T>(&self, work: impl FnOnce() -> T) -> T {
        let _turn = self.turning.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        work()
    }

    /// groups (tools): what is on a document, read without opening or locking it. The open one is as the hub has it.
    pub(crate) fn peek(&self, hub: &Hub, id: &str) -> Result<Stage, Problem> {
        if hub.doc().0 == id {
            return Ok(hub.stage());
        }
        let path = self.path(id).filter(|path| path.is_file()).ok_or(Problem::Unknown)?;
        read(&path).map_err(Problem::Unreadable)
    }

    pub(crate) fn folder(&self) -> Option<PathBuf> {
        Some(self.main.as_ref()?.parent().unwrap_or(Path::new("")).join("canvases"))
    }

    pub(crate) fn path(&self, id: &str) -> Option<PathBuf> {
        if id == MAIN {
            return self.main.clone();
        }
        is_id(id).then(|| self.folder().map(|folder| folder.join(format!("{id}.json")))).flatten()
    }

    /// The name of a document's file, to tell two documents of the same title apart.
    pub fn file_name(&self, id: &str) -> Option<String> {
        Some(self.path(id)?.file_name()?.to_string_lossy().into_owned())
    }

    /// The documents that have a file, the one changed last first.
    fn files(&self) -> Vec<(String, PathBuf, SystemTime)> {
        let mut files = Vec::new();
        if let Some(main) = &self.main
            && let Some(time) = changed(main)
        {
            files.push((MAIN.to_owned(), main.clone(), time));
        }
        let entries = self.folder().and_then(|folder| std::fs::read_dir(folder).ok());
        for entry in entries.into_iter().flatten().flatten() {
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|name| name.strip_suffix(".json")).filter(|id| is_id(id)) else {
                continue;
            };
            if let Some(time) = changed(&entry.path()) {
                files.push((id.to_owned(), entry.path(), time));
            }
        }
        files.sort_by(|one, other| other.2.cmp(&one.2).then_with(|| one.0.cmp(&other.0)));
        files
    }

    /// The document in the file a person named, or an empty one if there is no such file yet.
    pub fn main(&self) -> anyhow::Result<Opened> {
        let stage = match &self.main {
            Some(path) if path.exists() => {
                // Starting empty would overwrite the file with the next change, so a damaged one stops here instead.
                read(path).map_err(|e| anyhow!("{} is not a canvas this version can open: {e}", path.display()))?
            }
            _ => Stage::default(),
        };
        // A file of a library that is named as the main file goes on saying which document it is.
        let text = self.main.as_ref().and_then(|path| std::fs::read_to_string(path).ok());
        let tag = text.and_then(|text| serde_json::from_str::<Value>(&text).ok()?["id"].as_str().map(str::to_owned));
        Ok(Opened { id: MAIN.into(), stage, file: self.main.clone(), lock: None, tag })
    }

    /// Everything that can fail about opening a document, before anything else is put away for it.
    fn prepare(&self, id: &str) -> Result<Opened, Problem> {
        if id == MAIN {
            return self.main().map_err(|error| Problem::Unreadable(format!("{error:#}")));
        }
        let path = self.path(id).filter(|path| path.exists()).ok_or(Problem::Unknown)?;
        let lock = hub::lock(&path).map_err(|error| Problem::Busy(format!("{error:#}")))?;
        let stage = read(&path).map_err(Problem::Unreadable)?;
        Ok(Opened { id: id.into(), stage, file: Some(path), lock: Some(lock), tag: Some(id.into()) })
    }

    /// The document to begin with: the file the person named, or else the one that was changed last, as long as it can
    /// be opened.
    pub fn resume(&self) -> anyhow::Result<Opened> {
        if self.named {
            // A new file is an empty canvas and a damaged one stops here, whatever else lies beside it.
            return self.main();
        }
        for (id, ..) in self.files() {
            match self.prepare(&id) {
                Ok(opened) => return Ok(opened),
                Err(problem) => eprintln!("Canvas {id} was left out. {}", problem.text()),
            }
        }
        // With nothing else to open, a damaged file stops here with what is wrong with it, as it always did.
        self.main()
    }

    /// What Home shows: every document, the one changed last first, each with the number it is called by.
    pub fn list(&self, hub: &Hub) -> Value {
        let (list, openable) = self.found(hub);
        *self.listed.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = openable;
        list
    }

    /// The same list for whoever only reads it, such as the assistant: the numbers a person goes by stay as they are.
    pub fn read(&self, hub: &Hub) -> Value {
        self.found(hub).0
    }

    /// Every document, and those of them that can be opened, in the order of their numbers.
    fn found(&self, hub: &Hub) -> (Value, Vec<String>) {
        let (active, _) = hub.doc();
        let mut found: Vec<(String, u64, Result<Stage, String>)> = Vec::new();
        let mut pictures = Vec::new();
        for (id, path, time) in self.files() {
            let stage = if id == active { Ok(hub.stage()) } else { read(&path) };
            pictures.push(crate::assets::folder_of(&path));
            found.push((id, millis(time), stage));
        }
        // Home draws every canvas small, with its pictures, so a page may be shown those of canvases that are not open.
        if let Some(store) = hub.pictures() {
            store.lists(pictures);
        }
        if !found.iter().any(|(id, ..)| *id == active) {
            // It has no file before its first change.
            found.insert(0, (active.clone(), millis(SystemTime::now()), Ok(hub.stage())));
        }
        // What cannot be opened has no number, so it comes after everything that has one.
        found.sort_by_key(|(.., stage)| stage.is_err());
        let openable: Vec<String> =
            found.iter().filter(|(.., stage)| stage.is_ok()).map(|(id, ..)| id.clone()).collect();
        let entries = found.iter().enumerate().map(|(i, (id, time, stage))| entry(id, i + 1, *time, stage));
        let canvases: Vec<Value> = entries.collect();
        let home = openable.len() > 1 && !self.chosen.load(Relaxed);
        (json!({"active": active, "home": home, "create": self.main.is_some(), "canvases": canvases}), openable)
    }

    /// The document a spoken number means: the one that stood there in the list that was given out last.
    pub fn numbered(&self, hub: &Hub, n: usize) -> Option<String> {
        let listed = || self.listed.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
        if listed().is_empty() {
            self.list(hub);
        }
        listed().get(n.checked_sub(1)?).cloned()
    }

    /// Opens a document for every viewport. If it cannot be opened, the open one stays as it is. Returns its title.
    pub fn open(&self, hub: &Hub, id: &str) -> Result<String, Problem> {
        // The title is of what this opened, also if another one is opened right after it.
        self.open_from(hub, id, |_| true).map(|came| match came {
            Came::Already(title) | Came::Led(_, title) => title,
            Came::Overtaken => String::new(),
        })
    }

    /// Opens it for someone who decided at an earlier opening, only if `may` says so of the opening that is there
    /// now. That is asked where no other opening can come in between, and the opening it led to is read there too.
    pub fn open_from(&self, hub: &Hub, id: &str, may: impl FnOnce(u64) -> bool) -> Result<Came, Problem> {
        let _turn = self.turning.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if !may(hub.turn()) {
            return Ok(Came::Overtaken);
        }
        let led = hub.doc().0 != id;
        if led {
            let opened = self.prepare(id)?;
            hub.switch(opened).map_err(Problem::Unkept)?;
        }
        self.chosen.store(true, Relaxed);
        let title = title(&hub.stage()).to_owned();
        Ok(if led { Came::Led(hub.turn(), title) } else { Came::Already(title) })
    }

    /// The person goes on with the document that is open, which is their choice of it. Nothing is opened for this: if
    /// another one was opened in the meantime, that was the choice.
    pub fn stay(&self, hub: &Hub, id: &str) {
        let _turn = self.turning.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if hub.doc().0 == id {
            self.chosen.store(true, Relaxed);
        }
    }

    /// Makes a new, empty document and opens it. It gets its file with its first change. An open document that is
    /// still empty and unsaved is that new one already.
    pub fn create(&self, hub: &Hub) -> Result<String, Problem> {
        let folder = self.folder().ok_or(Problem::Unsaved)?;
        let _turn = self.turning.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        self.chosen.store(true, Relaxed);
        if hub.is_blank() {
            return Ok(hub.doc().0);
        }
        let mut n = millis(SystemTime::now());
        let (id, file, lock) = loop {
            let id = base36(n);
            n += 1;
            let file = folder.join(format!("{id}.json"));
            if !is_id(&id) || file.exists() {
                continue;
            }
            let lock = hub::lock(&file).map_err(|error| Problem::Busy(format!("{error:#}")))?;
            // Another canvas beside this library may have made and saved it before the lock was had.
            if !file.exists() {
                break (id, file, lock);
            }
        };
        let tag = Some(id.clone());
        let new = Opened { id: id.clone(), stage: Stage::default(), file: Some(file), lock: Some(lock), tag };
        hub.switch(new).map_err(Problem::Unkept)?;
        Ok(id)
    }
}

/// One document as Home shows it. `preview` is the scene of its first surface in view, as stage messages have it.
fn entry(id: &str, n: usize, changed: u64, stage: &Result<Stage, String>) -> Value {
    let stage = match stage {
        Ok(stage) => stage,
        Err(problem) => return json!({"id": id, "title": id, "changed": changed, "problem": problem}),
    };
    let mut kinds: Vec<&str> = Vec::new();
    for surface in &stage.surfaces {
        if !kinds.contains(&surface.module.as_str()) {
            kinds.push(&surface.module);
        }
    }
    let scene = stage.current().or(stage.surfaces.first()).map(|surface| surface.module().paint(surface));
    // The small picture is flat. A scene in three dimensions, or a huge one, is named by its kinds instead.
    let preview = scene.filter(|scene| scene.space.is_none()).and_then(|scene| serde_json::to_string(&scene).ok());
    let preview: Option<Value> =
        preview.filter(|text| text.len() <= PREVIEW).and_then(|text| serde_json::from_str(&text).ok());
    json!({
        "id": id,
        "n": n,
        "title": title(stage),
        "changed": changed,
        "kinds": kinds,
        "surfaces": stage.surfaces.len(),
        "things": stage.surfaces.iter().map(|surface| surface.things.len()).sum::<usize>(),
        "preview": preview,
        "problem": null,
    })
}

/// The number in "open three". People have a handful of canvases in view, and a transcript writes either form.
fn number(word: &str) -> Option<usize> {
    const WORDS: &str = "one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen \
                         sixteen seventeen eighteen nineteen twenty";
    let spoken = WORDS.split_whitespace().position(|known| known == word).map(|at| at + 1);
    spoken.or_else(|| word.parse().ok().filter(|n| (1..=99).contains(n) && word.len() <= 2))
}

/// What these words ask of the library, if they are all a person said. `words` are in lower case.
pub fn asked(words: &[&str]) -> Option<Ask> {
    match words {
        // "open three" alone is for the page that shows Home, where the numbers can be seen.
        ["open", "canvas", n] => number(n).map(Ask::Open),
        ["new", "canvas"] => Some(Ask::New),
        _ => None,
    }
}

/// Does what was asked in a word, without the assistant. Whoever said it hears if that was not possible.
pub fn at_once(hub: &Hub, ask: Ask) {
    let library = hub.library().clone();
    let done = match ask {
        Ask::New => library.create(hub).map_err(|problem| problem.text()),
        Ask::Open(n) => match library.numbered(hub, n) {
            Some(id) => library.open(hub, &id).map_err(|problem| problem.text()),
            None => Err(format!("There is no canvas {n}.")),
        },
    };
    match done {
        // Home has done what it was there for, in every window.
        Ok(_) => hub.tell(json!({"type": "do", "what": "no-home"})),
        Err(problem) => hub.tell(json!({"type": "problem", "text": problem})),
    }
}

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/canvases", get(list).post(create)).route("/canvases/{id}/open", post(open))
}

async fn list(State(app): State<Arc<App>>) -> Json<Value> {
    Json(app.hub.library().list(&app.hub))
}

async fn create(State(app): State<Arc<App>>) -> Response {
    match app.hub.library().create(&app.hub) {
        Ok(id) => (StatusCode::CREATED, Json(json!({"id": id}))).into_response(),
        Err(problem) => (problem.status(), problem.text()).into_response(),
    }
}

/// With `stay` as its body, this only says that the person goes on with that document, and opens nothing.
async fn open(State(app): State<Arc<App>>, Named(id): Named<String>, body: String) -> Response {
    if body == "stay" {
        app.hub.library().stay(&app.hub, &id);
        return Json(json!({"id": app.hub.doc().0})).into_response();
    }
    match app.hub.library().open(&app.hub, &id) {
        Ok(title) => Json(json!({"id": id, "title": title})).into_response(),
        Err(problem) => (problem.status(), problem.text()).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own for one test, and the main file in it.
    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("gruve-canvas-library-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        folder.join("canvas.json")
    }

    fn start(main: &Path) -> Hub {
        let library = Arc::new(Library::beside(Some(main.to_owned())).unwrap());
        let opened = library.resume().unwrap();
        Hub::with(library, opened)
    }

    fn board(title: &str) -> Vec<Value> {
        vec![
            json!({"op": "open", "surface": "s", "module": "board", "title": title}),
            json!({"kind": "note", "id": "a", "text": "a"}),
        ]
    }

    fn list(hub: &Hub) -> Vec<Value> {
        hub.library().list(hub)["canvases"].as_array().unwrap().clone()
    }

    /// Makes file times differ, which is what the order goes by.
    fn later() {
        std::thread::sleep(std::time::Duration::from_millis(15));
    }

    fn done(main: &Path) {
        std::fs::remove_dir_all(main.parent().unwrap()).unwrap();
    }

    #[test]
    fn the_file_a_person_has_is_a_document_and_stays_as_it_is() {
        let main = scratch("main");
        let hub = start(&main);
        assert_eq!(hub.doc().0, MAIN);
        hub.edit(&board("Kept")).unwrap();
        let saved = std::fs::read_to_string(&main).unwrap();
        // Today's shape: a stage and nothing else.
        let keys: Vec<_> =
            serde_json::from_str::<Value>(&saved).unwrap().as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, ["surfaces", "shown"]);
        // Listing it and putting it away for another leaves every byte.
        later();
        let new = hub.library().create(&hub).unwrap();
        assert_ne!(new, MAIN);
        assert_eq!(list(&hub).len(), 2);
        assert_eq!(std::fs::read_to_string(&main).unwrap(), saved);
        assert_eq!(hub.library().open(&hub, MAIN).unwrap(), "Kept");
        assert_eq!(std::fs::read_to_string(&main).unwrap(), saved);
        done(&main);
    }

    #[test]
    fn a_file_the_person_names_is_the_canvas_to_begin_with() {
        let main = scratch("named");
        let hub = start(&main);
        hub.edit(&board("Main")).unwrap();
        later();
        hub.library().create(&hub).unwrap();
        hub.edit(&board("Newer")).unwrap();
        drop(hub);
        let begin = |file: &Path| {
            let library = Library::beside(Some(file.to_owned())).unwrap().named(true);
            library.resume().map(|opened| (opened.id, title(&opened.stage).to_owned()))
        };
        // Without a name it goes on with the one changed last, and with a name with that file.
        assert_eq!(title(&start(&main).stage()), "Newer");
        assert_eq!(begin(&main).unwrap(), (MAIN.to_owned(), "Main".to_owned()));
        // A file that is not there yet is an empty canvas, and a damaged one is no reason to open another.
        let fresh = main.with_file_name("work.json");
        assert_eq!(begin(&fresh).unwrap(), (MAIN.to_owned(), "Untitled".to_owned()));
        std::fs::write(&fresh, "{").unwrap();
        assert!(begin(&fresh).is_err());
        done(&main);
    }

    #[test]
    fn a_new_canvas_gets_its_own_file_with_its_first_change() {
        let main = scratch("new");
        let hub = start(&main);
        // An empty canvas that was never saved is the new one already.
        assert_eq!(hub.library().create(&hub).unwrap(), MAIN);
        hub.edit(&board("First")).unwrap();
        let id = hub.library().create(&hub).unwrap();
        let file = main.parent().unwrap().join("canvases").join(format!("{id}.json"));
        assert!(!file.exists());
        assert!(hub.stage().surfaces.is_empty());
        hub.edit(&board("Second")).unwrap();
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(saved["id"], json!(id));
        // An older version reads it as the stage it is.
        assert_eq!(Stage::load(&saved.to_string()).unwrap(), hub.stage());
        assert!(std::fs::read_to_string(&main).unwrap().contains("First"));
        done(&main);
    }

    #[test]
    fn the_list_is_recent_first_and_says_what_each_canvas_holds() {
        let main = scratch("list");
        let hub = start(&main);
        hub.edit(&board("Budget")).unwrap();
        later();
        hub.library().create(&hub).unwrap();
        hub.edit(&board("Sign-up")).unwrap();
        hub.edit(&[json!({"op": "open", "surface": "c", "module": "chart", "title": "Costs"})]).unwrap();
        hub.edit(&[json!({"op": "show", "surfaces": ["s"]})]).unwrap();
        // Started again, nobody has said yet which one they want.
        drop(hub);
        let hub = start(&main);
        let listed = hub.library().list(&hub);
        assert_eq!(
            (&listed["home"], &listed["create"], &listed["active"]),
            (&json!(true), &json!(true), &json!(hub.doc().0))
        );
        let all = listed["canvases"].as_array().unwrap();
        let brief = |entry: &Value| (entry["n"].clone(), entry["title"].clone(), entry["kinds"].clone());
        assert_eq!(brief(&all[0]), (json!(1), json!("Sign-up"), json!(["board", "chart"])));
        assert_eq!(brief(&all[1]), (json!(2), json!("Budget"), json!(["board"])));
        assert_eq!((&all[0]["surfaces"], &all[0]["things"]), (&json!(2), &json!(1)));
        assert!(all[1]["changed"].as_u64().unwrap() < all[0]["changed"].as_u64().unwrap());
        assert!(!all[1]["preview"]["nodes"].as_array().unwrap().is_empty());
        // Once someone has chosen, nobody is asked again.
        hub.library().open(&hub, MAIN).unwrap();
        assert_eq!(hub.library().list(&hub)["home"], json!(false));
        done(&main);
    }

    #[test]
    fn a_damaged_file_is_listed_last_without_a_number_and_left_alone() {
        let main = scratch("damaged");
        let folder = main.parent().unwrap().join("canvases");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("broken.json"), "{").unwrap();
        std::fs::write(folder.join("notes.txt"), "not a canvas").unwrap();
        let hub = start(&main);
        hub.edit(&board("Whole")).unwrap();
        let all = list(&hub);
        assert_eq!(all.len(), 2);
        assert_eq!((&all[0]["n"], &all[1]["n"], &all[1]["id"]), (&json!(1), &Value::Null, &json!("broken")));
        assert!(all[1]["problem"].is_string());
        assert_eq!(hub.library().list(&hub)["home"], json!(false), "one canvas that opens is no choice");
        assert!(matches!(hub.library().open(&hub, "broken"), Err(Problem::Unreadable(_))));
        assert_eq!(hub.library().numbered(&hub, 2), None);
        assert_eq!(std::fs::read_to_string(folder.join("broken.json")).unwrap(), "{");
        assert_eq!(hub.doc().0, MAIN);
        done(&main);
    }

    #[test]
    fn a_name_can_never_leave_the_folder() {
        let main = scratch("names");
        // The folder is there, so that a way out of it would lead somewhere.
        std::fs::create_dir_all(main.parent().unwrap().join("canvases/x")).unwrap();
        std::fs::write(main.parent().unwrap().join("secret.json"), r#"{"surfaces":[],"shown":[]}"#).unwrap();
        let hub = start(&main);
        for id in ["../secret", "..", "a/b", "", "A", "a.b", "canvases/x", &"a".repeat(41)] {
            assert_eq!(hub.library().open(&hub, id), Err(Problem::Unknown), "{id}");
        }
        assert_eq!(hub.library().open(&hub, "missing"), Err(Problem::Unknown));
        done(&main);
    }

    #[test]
    fn opening_puts_away_what_belonged_to_the_other_canvas() {
        let main = scratch("switch");
        let hub = start(&main);
        hub.edit(&board("One")).unwrap();
        hub.library().create(&hub).unwrap();
        hub.edit(&board("Two")).unwrap();
        let two = hub.doc().0;
        hub.library().open(&hub, MAIN).unwrap();
        assert_eq!(title(&hub.stage()), "One");
        assert!(!hub.step(true), "the other canvas's history is not this one's");
        // Numbers go on where this canvas was, not where the other one is.
        let report = hub.edit(&[json!({"kind": "note", "id": "b", "text": "b"})]).unwrap();
        assert_eq!(report, "Done. New: #2 b.");
        hub.library().open(&hub, &two).unwrap();
        assert_eq!(hub.stage().current().unwrap().things.len(), 1);
        done(&main);
    }

    #[test]
    fn an_opening_that_is_only_wanted_from_another_opening_opens_nothing() {
        let main = scratch("from");
        let hub = start(&main);
        hub.edit(&board("Budget")).unwrap();
        let trip = hub.library().create(&hub).unwrap();
        hub.edit(&board("Trip")).unwrap();
        let now = hub.turn();
        assert_eq!(hub.library().open_from(&hub, "main", |turn| turn != now), Ok(Came::Overtaken));
        assert_eq!((hub.doc().0, hub.turn()), (trip.clone(), now));
        assert_eq!(hub.library().open_from(&hub, &trip, |turn| turn == now), Ok(Came::Already("Trip".into())));
        // It says what it opened itself, whatever is opened after it.
        assert_eq!(hub.library().open_from(&hub, "main", |turn| turn == now), Ok(Came::Led(now + 1, "Budget".into())));
        assert_eq!(hub.doc().0, "main");
        std::fs::remove_dir_all(main.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_canvas_that_cannot_be_opened_leaves_the_open_one_in_place() {
        let main = scratch("refused");
        let hub = start(&main);
        hub.edit(&board("Mine")).unwrap();
        hub.library().create(&hub).unwrap();
        hub.edit(&board("Other")).unwrap();
        let other = hub.doc().0;
        hub.library().open(&hub, MAIN).unwrap();
        let file = main.parent().unwrap().join("canvases").join(format!("{other}.json"));
        // Someone else has it.
        let held = hub::lock(&file).unwrap();
        assert!(matches!(hub.library().open(&hub, &other), Err(Problem::Busy(_))));
        drop(held);
        let before = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, "{").unwrap();
        assert!(matches!(hub.library().open(&hub, &other), Err(Problem::Unreadable(_))));
        assert_eq!(hub.doc().0, MAIN);
        hub.edit(&[json!({"kind": "note", "id": "b", "text": "b"})]).unwrap();
        assert!(std::fs::read_to_string(&main).unwrap().contains("\"b\""));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{");
        std::fs::write(&file, before).unwrap();
        assert_eq!(hub.library().open(&hub, &other).unwrap(), "Other");
        done(&main);
    }

    #[test]
    fn it_begins_with_the_canvas_that_was_changed_last() {
        let main = scratch("resume");
        let hub = start(&main);
        hub.edit(&board("Old")).unwrap();
        later();
        let new = hub.library().create(&hub).unwrap();
        hub.edit(&board("Recent")).unwrap();
        drop(hub);
        let hub = start(&main);
        assert_eq!((hub.doc().0, title(&hub.stage())), (new, "Recent"));
        done(&main);
    }

    #[test]
    fn a_spoken_number_means_the_list_that_was_given_out() {
        let main = scratch("numbers");
        let hub = start(&main);
        hub.edit(&board("One")).unwrap();
        later();
        hub.library().create(&hub).unwrap();
        hub.edit(&board("Two")).unwrap();
        let two = hub.doc().0;
        // Nobody has seen a list yet, so the numbers are those of the one they would get.
        assert_eq!(hub.library().numbered(&hub, 2).as_deref(), Some(MAIN));
        later();
        hub.library().open(&hub, MAIN).unwrap();
        hub.edit(&[json!({"kind": "note", "id": "b", "text": "b"})]).unwrap();
        // Behind the list on the screen the order is another one now. "Two" still means what stands there.
        assert_eq!(hub.library().numbered(&hub, 2).as_deref(), Some(MAIN));
        at_once(&hub, Ask::Open(1));
        assert_eq!(hub.doc().0, two);
        assert_eq!(hub.library().numbered(&hub, 0), None);
        assert_eq!(hub.library().numbered(&hub, 3), None);
        done(&main);
    }

    #[test]
    fn a_file_of_the_library_that_is_named_as_the_main_file_keeps_saying_which_it_is() {
        let main = scratch("tag");
        let hub = start(&main);
        hub.edit(&board("One")).unwrap();
        hub.library().create(&hub).unwrap();
        hub.edit(&board("Two")).unwrap();
        let id = hub.doc().0;
        let file = main.parent().unwrap().join("canvases").join(format!("{id}.json"));
        drop(hub);
        let hub = Hub::open(Some(file.clone())).unwrap();
        hub.edit(&[json!({"kind": "note", "id": "b", "text": "b"})]).unwrap();
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!((hub.doc().0.as_str(), &saved["id"]), (MAIN, &json!(id)));
        done(&main);
    }

    #[test]
    fn words_for_the_library_are_only_whole_sentences() {
        let asked = |text: &str| asked(&text.split(' ').collect::<Vec<_>>());
        for text in ["open canvas three", "open canvas 3"] {
            assert_eq!(asked(text), Some(Ask::Open(3)), "{text}");
        }
        assert_eq!(asked("open canvas twenty"), Some(Ask::Open(20)));
        assert_eq!(asked("open canvas 42"), Some(Ask::Open(42)));
        assert_eq!(asked("new canvas"), Some(Ask::New));
        // A number alone means something only where the numbers are seen, and the rest is for the assistant.
        let other = ["open three", "canvas three", "open number three", "make a new canvas", "open three more cards"];
        for text in other.into_iter().chain(["open", "open canvas 0", "open canvas 100", "open canvas 007", "canvas"]) {
            assert_eq!(asked(text), None, "{text}");
        }
    }

    #[test]
    fn pictures_are_kept_beside_the_canvas_that_is_open() {
        use crate::assets::{Assets, folder_of, samples};
        let main = scratch("pictures");
        let hub = start(&main);
        // A store of its own, as the one of the process belongs to every test at once.
        let pictures: &'static Assets = Box::leak(Box::default());
        hub.keeps_pictures(pictures);
        hub.edit(&board("First")).unwrap();
        let first = pictures.put(&samples::png(4, 3)).unwrap().hash;
        assert!(folder_of(&main).join(&first).is_file());
        let id = hub.library().create(&hub).unwrap();
        let file = main.parent().unwrap().join("canvases").join(format!("{id}.json"));
        // The new canvas has no pictures, and the one it is given is written beside its own file.
        assert_eq!((pictures.picture(&first), pictures.get(&first).is_some()), (None, false));
        // Home lists both, and draws the first one small: its picture can be shown, and is still none of this canvas.
        let shown = |hash: &str| pictures.shown(hash).map(|(_, bytes)| bytes.to_vec());
        hub.library().list(&hub);
        assert_eq!(shown(&first), Some(samples::png(4, 3)));
        assert_eq!((pictures.picture(&first), pictures.get(&first).is_some()), (None, false));
        assert_eq!(shown(&crate::assets::sha256(b"none")), None);
        let second = pictures.put(&samples::gif(2, 2)).unwrap().hash;
        assert!(folder_of(&file).join(&second).is_file());
        assert!(!folder_of(&main).join(&second).exists());
        hub.edit(&board("Second")).unwrap();
        // Opened again, each shows its own and not the other's.
        hub.library().open(&hub, MAIN).unwrap();
        assert_eq!(pictures.picture(&first).map(|picture| picture.size), Some([4, 3]));
        assert_eq!(pictures.picture(&second), None);
        hub.library().open(&hub, &id).unwrap();
        assert_eq!(pictures.picture(&second).map(|picture| picture.size), Some([2, 2]));
        assert_eq!(pictures.picture(&first), None);
        // A folder of pictures in the library is no canvas.
        assert_eq!(list(&hub).len(), 2);
        done(&main);
    }

    #[test]
    fn without_a_file_there_is_one_canvas_and_no_second() {
        let hub = Hub::open(None).unwrap();
        hub.edit(&board("Only")).unwrap();
        let listed = hub.library().list(&hub);
        assert_eq!((&listed["create"], &listed["home"]), (&json!(false), &json!(false)));
        assert_eq!(listed["canvases"].as_array().unwrap().len(), 1);
        assert_eq!(hub.library().create(&hub), Err(Problem::Unsaved));
        assert_eq!(hub.library().open(&hub, MAIN).unwrap(), "Only");
    }
    #[test]
    fn a_canvas_that_is_not_open_is_read_and_held_without_being_opened() {
        let main = scratch("closed");
        let hub = start(&main);
        hub.edit(&board("Budget")).unwrap();
        let trip = hub.library().create(&hub).unwrap();
        hub.edit(&board("Trip")).unwrap();
        let (library, turn) = (hub.library(), hub.turn());
        // Reading: the one in its file, the open one as the hub has it, and nothing that is no canvas.
        assert_eq!(title(&library.peek(&hub, MAIN).unwrap()), "Budget");
        assert_eq!(title(&library.peek(&hub, &trip).unwrap()), "Trip");
        for wrong in ["nothing", "../canvas", "_groups", ""] {
            assert_eq!(library.peek(&hub, wrong).err(), Some(Problem::Unknown), "{wrong}");
            assert_eq!(library.closed(&hub, wrong).err(), Some(Problem::Unknown), "{wrong}");
        }
        // Holding, to change it in its file: never the open one, which the hub changes.
        assert!(matches!(library.closed(&hub, &trip).err(), Some(Problem::Busy(_))));
        let held = library.closed(&hub, MAIN).ok().unwrap();
        assert_eq!((held.id.as_str(), title(&held.stage)), (MAIN, "Budget"));
        assert_eq!(held.file.as_deref(), Some(main.as_path()));
        drop(held);
        assert_eq!((hub.doc().0, hub.turn()), (trip.clone(), turn), "nothing was opened for any of this");
        // One of the folder is locked for as long as it is held, so nothing else opens or changes it meanwhile.
        library.open(&hub, MAIN).unwrap();
        let held = library.closed(&hub, &trip).ok().unwrap();
        assert_eq!(held.tag.as_deref(), Some(trip.as_str()));
        assert!(matches!(library.open(&hub, &trip), Err(Problem::Busy(_))));
        drop(held);
        library.open(&hub, &trip).unwrap();
        done(&main);
        // Without a file there is no other canvas to hold.
        let alone = Hub::open(None).unwrap();
        assert_eq!(alone.library().closed(&alone, "nothing").err(), Some(Problem::Unsaved));
    }
}
