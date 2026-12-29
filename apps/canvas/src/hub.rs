//! The one live canvas: applies edits, remembers history, saves, and tells every open viewport.

use std::fs::{File, Permissions, TryLockError};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Instant;

use anyhow::{Context, anyhow};
use serde_json::{Map, Value, json};
use tokio::sync::broadcast;

use crate::assets::{self, Assets};
use crate::assistant::Session;
use crate::embed;
use crate::feeds::Feeds;
use crate::interact;
use crate::library::{self, Library, Opened};
use crate::modules::{self, Gesture};
use crate::names::Names;
use crate::navigation::Trail;
use crate::news;
use crate::stage::{Applied, Stage};

/// Undo steps kept. A step is a small document, so this is about memory only in extreme cases.
const HISTORY: usize = 200;

pub struct Hub {
    state: Mutex<State>,
    viewports: broadcast::Sender<Arc<str>>,
    /// The other documents this canvas can turn to.
    library: Arc<Library>,
    /// What the pages show of the canvas. It is no part of it, so it is neither saved nor undone.
    pub sight: crate::viewport::Sight,
    /// The pictures of chosen things that windows are making.
    pub exports: crate::assistant::export::Exports,
    /// Where wishes for another model go in. Whoever carries them out follows the session from here.
    pub models: crate::assistant::models::Door,
    /// What the person drew with the laser pointer and the assistant has not heard of. No part of the canvas either.
    pub marks: crate::laser::Marks,
    /// Where pictures are kept, once someone said so. They follow the document that is open.
    pictures: OnceLock<&'static Assets>,
    /// Browser lane: the pages and their private browser. Off unless the canvas was started with them.
    pub browser: Arc<crate::browser::Browser>,
}

#[derive(Default)]
struct State {
    /// Which document of the library this is.
    doc: String,
    /// Counts the stage messages that went to the viewports, over all documents, so that none is taken for an older one.
    rev: u64,
    /// Where the document is saved, if anywhere.
    file: Option<PathBuf>,
    /// Held for as long as the document is open.
    _lock: Option<File>,
    /// What the saved file says it is, if it says so. The file a person already had is never given such a name.
    tag: Option<String>,
    /// How many times another document was opened. What the assistant writes carries the number that stood here when
    /// the words it answers were said, so that an answer about one document is never painted on another.
    turn: u64,
    /// The last change could not be saved, so the file is behind what is shown.
    unsaved: bool,
    /// The title of this document, until the assistant is told that it was opened in place of another.
    opened: Option<String>,
    stage: Stage,
    names: Names,
    past: Vec<Stage>,
    future: Vec<Stage>,
    dragging: Option<Drag>,
    /// The hand that took something last and may still go on, also after an edit has ended its step in the history.
    hand: Option<Hand>,
    /// What the assistant is still writing, and the stage with the edits that already work. Never saved.
    draft: Option<(Vec<Written>, Stage)>,
    /// The stage as the assistant knows it, or `None` if it knows nothing yet.
    known: Option<Stage>,
    /// The surfaces and ids of what a person dragged since the assistant heard about it.
    held: Vec<(String, String)>,
    /// Counts the calls the assistant has begun to write.
    calls: u64,
    /// The last call begun before the person turned to another surface. Up to that one, calls leave the view alone.
    turned: u64,
    /// What they turned to, if that is only a draft yet.
    turned_to: Option<Vec<String>>,
    /// What they turned to last, whatever has come into view since.
    chosen: Vec<String>,
    /// Surfaces of which the assistant only heard the name, because they were out of view when it was told everything.
    untold: Vec<String>,
    /// What the assistant is doing.
    mood: &'static str,
    /// What it said last, as the viewports were told, and before that the texts that are still being heard.
    said: Vec<(String, Arc<str>)>,
    /// A viewport has a live conversation, or is about to.
    talking: bool,
    /// What the assistant told about its session.
    session: Session,
    /// The places the person was at, over all documents, to go back to.
    trail: Trail,
    /// chats (store): what the sources printed. Shown, and neither saved nor part of the history. Empty without `--feed`.
    feeds: Arc<Feeds>,
}

/// What drags one thing, from the moment a pointer takes it until it is released. It is over early if someone undoes the
/// drag or if another hand takes something. Whatever it still does then means nothing.
#[derive(Clone, Default)]
pub struct Hand {
    over: Arc<AtomicBool>,
}

impl Hand {
    fn is(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.over, &other.over)
    }
}

/// A thing that is being dragged. Until it is let go, that is no step in the history.
struct Drag {
    hand: Hand,
    /// Each step starts from here again, so that many small ones end where a big one does.
    from: Stage,
    /// Those of its things that had been moved by hand before.
    again: Vec<(String, String)>,
}

/// A call that the assistant writes, as far as it is known. Every edit names its surface.
#[derive(Clone, Debug, Default)]
pub struct Written {
    /// From `Hub::begin`.
    pub call: u64,
    /// From `Hub::turn`, when the words it answers were said.
    pub turn: u64,
    pub edits: Vec<Value>,
}

impl State {
    /// A document that was just opened: nothing has happened to it yet.
    fn of(Opened { id, stage, file, lock, tag }: Opened) -> Self {
        Self { names: Names::of(&stage), stage, doc: id, file, _lock: lock, tag, ..Self::default() }
    }

    fn advance(&mut self, next: Stage) {
        let before = std::mem::replace(&mut self.stage, next);
        self.remember(before);
    }

    /// Makes a drag a step in the history, if anything is different after it. Returns whether there was one. It has not
    /// been saved then, so the hub has to publish whatever happens next. The hand may still go on, with a new step.
    fn let_go(&mut self) -> bool {
        let Some(drag) = self.dragging.take() else { return false };
        if !drag.from.looks_like(&self.stage) {
            self.remember(drag.from);
        }
        true
    }

    /// The same, and the hand has nothing in it any more.
    fn take_away(&mut self) -> bool {
        self.hand.take().iter().for_each(|hand| hand.over.store(true, Relaxed));
        self.let_go()
    }

    fn remember(&mut self, before: Stage) {
        self.past.push(before);
        if self.past.len() > HISTORY {
            self.past.remove(0);
        }
        self.future.clear();
    }

    /// What a viewport needs to draw everything.
    fn message(&self) -> Arc<str> {
        let stage = self.draft.as_ref().map_or(&self.stage, |(_, stage)| stage);
        let shown = stage.in_view().map(|s| {
            // What a person would call each thing, to recognise it in what the assistant says. What stands on a link is
            // mostly a verb, which turns up in sentences about anything.
            let things = s.things.iter().filter(|t| !t.is_link());
            let mut names: Map<_, _> = things.map(|t| (t.id.clone(), t.name().into())).collect();
            // An embed is called what it shows. A page also learns which surface that is, to open it.
            let mut embeds = Map::new();
            for (thing, source) in embed::sources(s) {
                names.insert(thing.id.clone(), stage.surface(source).map_or("", embed::title).into());
                embeds.insert(thing.id.clone(), source.into());
            }
            // Browser lane: which things are page tiles. What a page shows is never in here.
            let pages = crate::browser::tile::among(s, &mut names);
            // chats (module): a chat is painted with the store in hand; it holds one feed and no embed. Beside another
            // surface its rows say that they are rows, since the things over there have numbers from 1 too.
            let chat = s.module == modules::chat::NAME;
            let beside = chat && stage.in_view().any(|other| other.module != modules::chat::NAME);
            let scene = if chat { modules::paint(s, &self.feeds, beside) } else { embed::scene(stage, s) };
            let handles = interact::handles(s);
            json!({
                "id": s.id, "module": s.module, "title": s.title, "scene": scene, "names": names, "embeds": embeds,
                "handles": handles, "pages": pages,
            })
        });
        let all = stage.surfaces.iter().map(|s| json!({"id": s.id, "title": s.title, "module": s.module}));
        json!({
            "type": "stage",
            "doc": self.doc,
            "rev": self.rev,
            // The pointer is in charge during a drag, so the painter follows it instead of gliding after it.
            "live": self.dragging.is_some(),
            "shown": shown.collect::<Vec<_>>(),
            "surfaces": all.collect::<Vec<_>>(),
            "trail": self.trail.told_over(&self.doc, &self.stage, stage),
        })
        .to_string()
        .into()
    }

    /// Puts what is being written on top of what there is now.
    fn refresh_draft(&mut self) {
        if let Some((calls, _)) = self.draft.take() {
            self.redraft(calls);
        }
    }

    /// Shows as many of the edits as already work, on top of the current stage.
    fn redraft(&mut self, calls: Vec<Written>) {
        let mut stage = self.stage.clone();
        for Written { call, edits, .. } in &calls {
            // The last edit may name something that is yet to come, and then the picture before it is the best there is.
            let best = (1..=edits.len()).rev().find_map(|n| self.imagine(&stage, *call, &edits[..n]).ok());
            if let Some(applied) = best {
                // The person may speak about anything they see from now on.
                self.names.show(*call, &applied);
                stage = applied.stage;
            }
        }
        self.draft = Some((calls, stage));
    }

    /// The assistant's edits on a stage. They bring into view what they open or show, unless the person has turned to
    /// another surface since the assistant began to write them.
    fn imagine(&self, stage: &Stage, call: u64, edits: &[Value]) -> Result<Applied, String> {
        let mut applied = stage.apply_after(&self.names, &self.names.complete(stage, call, edits))?;
        modules::chat::admit(&self.feeds, stage, &applied.stage)?; // chats (module)
        if call <= self.turned {
            let still_there = |id: &&String| applied.stage.surface(id).is_some();
            let chosen = self.turned_to.as_ref().filter(|ids| ids.iter().all(|id| still_there(&id)));
            let shown: Vec<_> = chosen.unwrap_or(&stage.shown).iter().filter(still_there).cloned().collect();
            if !shown.is_empty() {
                applied.stage.shown = shown;
            }
        }
        Ok(applied)
    }
}

fn brings_into_view(edit: &Value) -> bool {
    matches!(edit["op"].as_str(), Some("open" | "show"))
}

/// What a viewport hears if a batch does nothing but say from where a scene is seen or that it turns. The scene may be set
/// to that already and only a person has moved it since, and then nothing else would tell. Among other edits it says
/// nothing new, and the scene stays as the person left it.
fn aimed(edits: &[Value]) -> Option<Value> {
    let [edit] = edits else { return None };
    let side = edit.get("view").is_some();
    let asks = edit["op"] == "open" && (side || edit["turn"] == "yes");
    asks.then(|| json!({"type": "aim", "surface": edit["surface"], "side": side}))
}

fn mood_message(mood: &str) -> Arc<str> {
    json!({"type": "mood", "mood": mood}).to_string().into()
}

impl Hub {
    /// Opens the canvas saved in `file`, or an empty one. Without a file nothing is saved.
    #[cfg(test)]
    pub fn open(file: Option<PathBuf>) -> anyhow::Result<Self> {
        let library = Arc::new(Library::beside(file)?);
        let main = library.main()?;
        Ok(Self::with(library, main))
    }

    /// Begins with a document of `library` that was prepared completely.
    pub fn with(library: Arc<Library>, opened: Opened) -> Self {
        let mut state = State { mood: "away", ..State::of(opened) };
        // Where the person begins is the first place they can come back to.
        state.trail.saw(&state.doc, &state.stage, Instant::now());
        let state = Mutex::new(state);
        Self {
            state,
            viewports: broadcast::channel(64).0,
            library,
            sight: Default::default(),
            exports: Default::default(),
            models: Default::default(),
            marks: Default::default(),
            pictures: OnceLock::new(),
            browser: crate::browser::Browser::new(),
        }
    }

    /// Where the pictures are kept, once someone said so.
    pub fn pictures(&self) -> Option<&'static Assets> {
        self.pictures.get().copied()
    }

    /// Says where the pictures of this canvas are kept. From now on they are read and written beside the file of the
    /// document that is open, and follow when another one is opened.
    pub fn keeps_pictures(&self, pictures: &'static Assets) {
        let state = self.state();
        if self.pictures.set(pictures).is_ok() {
            pictures.turn_to(state.file.as_deref().map(assets::folder_of));
        }
    }

    pub fn library(&self) -> &Arc<Library> {
        &self.library
    }

    /// The document that is open, and the number of the last stage message about it.
    pub fn doc(&self) -> (String, u64) {
        let state = self.state();
        (state.doc.clone(), state.rev)
    }

    /// Whether the open document has anything in it or on disk, which is when it is worth keeping.
    pub fn is_blank(&self) -> bool {
        let state = self.state();
        state.stage.surfaces.is_empty() && !state.file.as_ref().is_some_and(|file| file.exists())
    }

    /// Puts the open document away and takes another in its place, for every viewport. What was prepared in `opened`
    /// cannot fail any more, so there is always a document. The conversation goes on and hears about it. A document
    /// whose last change is not in its file stays open instead, because putting it away would lose that change.
    pub fn switch(&self, opened: Opened) -> Result<(), String> {
        let mut state = self.state();
        // A drag is saved when it ends, and this ends it.
        if state.take_away() || state.unsaved {
            self.publish(&mut state)?;
        }
        let title = library::title(&opened.stage).to_owned();
        let old = std::mem::take(&mut *state);
        // Names, the history, drafts and what the assistant knows belong to the document that is put away.
        *state = State {
            mood: old.mood,
            said: old.said,
            talking: old.talking,
            calls: old.calls,
            rev: old.rev,
            turn: old.turn + 1,
            opened: Some(title),
            // The assistant is the same one, whatever it looks at.
            session: old.session,
            // The way back leads to the document that is put away.
            trail: old.trail,
            // chats (store): the sources go on, whatever document is open. Their pages were of the surfaces that are
            // put away, and a surface of the next document may have the name of one of them.
            feeds: old.feeds,
            ..State::of(opened)
        };
        // Its pictures are beside its own file. What the pages showed of the other document says nothing about this one.
        if let Some(pictures) = self.pictures.get() {
            pictures.turn_to(state.file.as_deref().map(assets::folder_of));
        }
        self.sight.put_away();
        self.sight.forget();
        state.feeds.put_away(); // chats (store)
        // What was drawn with the laser pointer was drawn on the canvas that is put away, and is gone with it.
        crate::laser::wipe(self);
        // Browser lane: what was revealed was revealed on the canvas that is put away. On this one every page starts
        // covered, also one that has a tile here.
        crate::browser::cover::put_away(&self.browser);
        self.tell_stage(&mut state);
        Ok(())
    }

    /// Sends the picture to every viewport, with a number that no earlier one had.
    fn tell_stage(&self, state: &mut State) {
        state.rev += 1;
        // Every change of what is kept in view comes by here, whoever made it. A draft is not kept.
        state.trail.saw(&state.doc, &state.stage, Instant::now());
        // Browser lane: a page whose last tile is gone is covered again, so that a new tile for it starts covered.
        crate::browser::cover::kept(&self.browser, &state.stage);
        // Nobody watching is fine.
        let _ = self.viewports.send(state.message());
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The picture and the assistant's mood as they are now, and everything that follows.
    pub fn watch(&self) -> (Vec<Arc<str>>, broadcast::Receiver<Arc<str>>) {
        let state = self.state();
        (vec![state.message(), mood_message(state.mood)], self.viewports.subscribe())
    }

    /// Sends what the assistant says, and keeps it for viewports that come while it is still being heard. A new text takes
    /// the place of the ones before it, unless they are `still_heard`.
    pub fn say(&self, line: &str, text: &str, done: bool, aloud: bool, still_heard: bool) {
        let message = json!({"type": "say", "line": line, "text": text, "done": done, "aloud": aloud});
        let message: Arc<str> = message.to_string().into();
        let said = &mut self.state().said;
        match said.iter_mut().find(|(other, _)| other == line) {
            Some((_, old)) => *old = message.clone(),
            None => {
                if !still_heard {
                    said.clear();
                }
                said.push((line.into(), message.clone()));
            }
        }
        let _ = self.viewports.send(message);
    }

    pub fn said(&self) -> Vec<Arc<str>> {
        self.state().said.iter().map(|(_, message)| message.clone()).collect()
    }

    /// chats (store): the feeds of this canvas.
    pub fn feeds(&self) -> Arc<Feeds> {
        self.state().feeds.clone()
    }

    /// chats (store): paints again for every viewport, because a feed has something new to show. Nothing on the canvas
    /// has changed, so nothing is saved and nothing becomes a step in the history or news for the assistant.
    pub fn refresh(&self) {
        let state = self.state();
        let _ = self.viewports.send(state.message());
    }

    /// Sends something that is not part of the canvas to every viewport.
    pub fn tell(&self, message: Value) {
        let _ = self.viewports.send(message.to_string().into());
    }

    pub fn talks(&self, talking: bool) {
        self.state().talking = talking;
    }

    pub fn talking(&self) -> bool {
        self.state().talking
    }

    /// The assistant's model, how long it thinks and what else it offers. Empty while it is away or has not told yet.
    pub fn session(&self) -> Session {
        self.state().session.clone()
    }

    pub fn learn(&self, change: impl FnOnce(&mut Session)) {
        change(&mut self.state().session);
        self.models.changed();
    }

    pub fn set_mood(&self, mood: &'static str) {
        self.state().mood = mood;
        let _ = self.viewports.send(mood_message(mood));
    }

    pub fn stage(&self) -> Stage {
        self.state().stage.clone()
    }

    /// The stage and which opening of a document it is of, read at once: whoever reads them one after the other can get
    /// the count of one canvas and the stage of the next.
    pub fn stage_at(&self) -> (u64, Stage) {
        let state = self.state();
        (state.turn, state.stage.clone())
    }

    /// What a page says it shows of a surface of the document `doc`. A report that was on its way when another document
    /// was opened says nothing about this one, so it is dropped. A page that names none means the open one.
    pub fn sees(&self, page: &crate::assistant::Page, doc: Option<&str>, report: crate::viewport::Report) {
        let state = self.state();
        if doc.is_none_or(|doc| doc == state.doc) {
            self.sight.keep(page, report);
        }
    }

    /// What the person sees: the stage with the edits that are still being written.
    pub fn picture(&self) -> Stage {
        let state = self.state();
        state.draft.as_ref().map_or(&state.stage, |(_, stage)| stage).clone()
    }

    /// The surfaces the person sees.
    pub fn view(&self) -> Vec<String> {
        self.picture().shown
    }

    /// The canvas in words for the assistant.
    pub fn look(&self) -> String {
        let state = &mut *self.state();
        state.untold.retain(|id| !state.stage.shown.contains(id));
        state.stage.describe() + &self.sight.tell(&state.stage, &state.stage.shown)
    }

    /// Gives a call that the assistant begins to write its place in time.
    pub fn begin(&self) -> u64 {
        let mut state = self.state();
        state.calls += 1;
        state.calls
    }

    /// Which opening of a document this is. Words are bound to it when they are said, and what answers them with it.
    pub fn turn(&self) -> u64 {
        self.state().turn
    }

    /// Which opening this is, if `doc` is the document that is open. A page names the document its words or its hand
    /// are for, and one that names none means the open one. Both are read at once: whoever checks the document first
    /// and reads the opening afterwards can bind words to a canvas that was opened in between.
    pub fn said_to(&self, doc: Option<&str>) -> Option<u64> {
        let state = self.state();
        doc.is_none_or(|doc| doc == state.doc).then_some(state.turn)
    }

    /// The assistant opened this document itself, with its own tool, which told it so. The news that another canvas
    /// was opened is for an opening it did not make. `turn` is the opening it led to: a later one is not meant.
    pub fn led(&self, turn: u64) {
        let mut state = self.state();
        if state.turn == turn {
            state.opened = None;
        }
    }

    /// Shows calls that the assistant is still writing, or stops showing them.
    pub fn draft(&self, calls: Vec<Written>) {
        let mut state = self.state();
        // What answers words that were said to another document is not shown on this one.
        let turn = state.turn;
        let calls: Vec<_> = calls.into_iter().filter(|written| written.turn == turn).collect();
        if calls.is_empty() && state.draft.is_none() {
            return;
        }
        state.draft = None;
        state.names.end(|call| calls.iter().any(|c| c.call == call));
        if !calls.is_empty() {
            state.redraft(calls);
        }
        self.tell_stage(&mut state);
    }

    /// Everything the assistant should hear about since it last did. After that it counts as known. `view` is what the
    /// person had in view when they spoke, which is what their words are about.
    pub fn news(&self, view: &[String]) -> Vec<String> {
        let state = &mut *self.state();
        let mut now = state.stage.clone();
        now.shown = view.iter().filter(|id| now.surface(id).is_some()).cloned().collect();
        let known = state.known.replace(now.clone());
        let mut news = news::since(known.as_ref(), &now, &std::mem::take(&mut state.held));
        if let Some(title) = state.opened.take() {
            news.insert(0, format!("The person opened another canvas, `{title}`."));
        }
        // What is new to it was just described.
        state.untold.retain(|id| known.as_ref().is_some_and(|known| known.surface(id).is_some()));
        let hidden = |id: &String| !now.shown.contains(id);
        if known.is_none() {
            state.untold = now.surfaces.iter().map(|s| s.id.clone()).filter(hidden).collect();
        } else {
            let seen = now.in_view().filter(|s| state.untold.contains(&s.id));
            news.extend(seen.map(|s| format!("As it is now: {}", now.told(s))));
            state.untold.retain(hidden);
        }
        let drafted = state.draft.as_ref().map(|(_, draft)| draft);
        let mut sees = Vec::new();
        for id in view {
            if now.surface(id).is_some() {
                sees.push(id.as_str());
            } else if drafted.is_some_and(|draft| draft.surface(id).is_some()) {
                news.push(format!("You are still painting `{id}`."));
                sees.push(id);
            } else {
                news.push(format!("The person said this about a surface `{id}` that is gone."));
            }
        }
        if !sees.is_empty() {
            news.push(format!("The person sees `{}`.", sees.join("`, `")));
        } else if view.is_empty() && (known.is_some() || !now.surfaces.is_empty()) {
            news.push("The person sees an empty canvas.".into());
        }
        news
    }

    /// Whether `news` would tell more than the assistant knows.
    pub fn has_news(&self, view: &[String]) -> bool {
        let state = self.state();
        match &state.known {
            _ if state.opened.is_some() => true,
            None => !state.stage.surfaces.is_empty(),
            Some(known) => {
                known.shown != view
                    || view.iter().any(|id| state.untold.contains(id))
                    || !news::since(Some(known), &state.stage, &[]).is_empty()
            }
        }
    }

    /// For an assistant that has seen nothing yet, or may have missed something.
    pub fn forget_known(&self) {
        self.marks.forget().into_iter().for_each(|again| self.tell(again));
        self.describe_anew();
    }

    /// For an assistant that wants everything in view described and has missed nothing: a stroke of the laser pointer
    /// is something that happened, and it stays told.
    pub fn describe_anew(&self) {
        self.sight.forget();
        self.state().known = None;
    }

    /// Carries out a call that the assistant wrote, in place of its draft. It knows what it wrote, so this is no news to
    /// it. `rest` is what it has written beyond this call, which stays a draft.
    pub fn paint(&self, written: &Written, rest: Vec<Written>) -> Result<String, String> {
        let mut state = self.state();
        if written.turn != state.turn {
            let title = library::title(&state.stage);
            return Err(format!(
                "The person opened another canvas, `{title}`, so nothing was painted. The words you are answering \
                 were said before that and were about the canvas that was put away: do not carry them out here \
                 unless the person asks again."
            ));
        }
        // What it still writes for another canvas is no draft here, as in `draft`.
        let rest: Vec<_> = rest.into_iter().filter(|rest| rest.turn == state.turn).collect();
        let result = state.imagine(&state.stage, written.call, &written.edits);
        state.names.end(|call| call != written.call);
        match result {
            Ok(applied) => {
                // Taking over the result paints the rest on top of it.
                state.draft = Some((rest, Stage::default())).filter(|(rest, _)| !rest.is_empty());
                if let Some(known) = &state.known {
                    state.known = Some(news::learn(known, &state.stage, &applied.stage));
                }
                if state.turned_to.as_ref().is_some_and(|ids| *ids == applied.stage.shown) {
                    // It is no draft any more.
                    state.turned_to = None;
                }
                let stays = written.call <= state.turned && written.edits.iter().any(brings_into_view);
                let mut report = self.apply(&mut state, applied);
                if let Some(aim) = aimed(&written.edits) {
                    let _ = self.viewports.send(aim.to_string().into());
                }
                let picture = state.draft.as_ref().map_or(&state.stage, |(_, stage)| stage);
                if stays && state.chosen.iter().all(|id| picture.surface(id).is_some()) {
                    report +=
                        &format!(" The view stays with the person, who turned to `{}`.", state.chosen.join("`, `"));
                }
                Ok(report)
            }
            Err(problem) => {
                // Take back what was shown too early.
                if state.draft.take().is_some() {
                    if !rest.is_empty() {
                        state.redraft(rest);
                    }
                    self.tell_stage(&mut state);
                }
                Err(problem)
            }
        }
    }

    /// chats (tools): applies a batch that answers words said to the opening `turn` of a document, from `Hub::turn`,
    /// and nothing if another document was opened since. `Err(None)` then.
    pub fn edit_for(&self, turn: u64, edits: &[Value]) -> Result<String, Option<String>> {
        let state = &mut *self.state();
        if state.turn != turn {
            return Err(None);
        }
        let applied = state.stage.apply_after(&state.names, edits).map_err(Some)?;
        modules::chat::admit(&state.feeds, &state.stage, &applied.stage).map_err(Some)?;
        Ok(self.apply(state, applied))
    }

    /// Applies a batch from anyone else.
    pub fn edit(&self, edits: &[Value]) -> Result<String, String> {
        let state = &mut *self.state();
        let applied = state.stage.apply_after(&state.names, edits)?;
        modules::chat::admit(&state.feeds, &state.stage, &applied.stage)?; // chats (module)
        Ok(self.apply(state, applied))
    }

    /// groups (tools): puts a surface that was carried over from another canvas on this one, as one step that can be
    /// undone, and tells every viewport. It answers words said to the opening `turn`, and does nothing if another
    /// document was opened since: `Err(None)` then. What is in view stays in view, and what came joins it: the person
    /// asked for it here, and must not have to ask again to see it.
    ///
    /// `for_good` is for a move, which takes the original away from the other canvas right after this. What came is
    /// then the only one there is, and no undo may take it away: the steps before it are forgotten, so that undo
    /// stops where it arrived. Things can still be removed here, and that can be undone.
    pub fn adopt(
        &self,
        turn: u64,
        carried: &crate::transfer::Carried,
        for_good: bool,
    ) -> Result<Adopted, Option<String>> {
        let state = &mut *self.state();
        if state.turn != turn {
            return Err(None);
        }
        let mut landed = crate::transfer::land(&state.stage, &state.names, carried).map_err(Some)?;
        if !landed.stage.shown.contains(&landed.surface) {
            landed.stage.shown.push(landed.surface.clone());
        }
        modules::chat::admit(&state.feeds, &state.stage, &landed.stage).map_err(Some)?;
        state.let_go();
        // Its things keep the numbers they had, and the surface is one that was here from now on.
        for surface in landed.stage.surfaces.iter().filter(|surface| state.stage.surface(&surface.id).is_none()) {
            surface.things.iter().for_each(|thing| state.names.give(&surface.id, &thing.id, thing.n));
            state.names.close(&surface.id);
        }
        state.advance(landed.stage);
        if for_good {
            state.past.clear();
        }
        let unsaved = self.publish(state).err();
        Ok(Adopted { surface: landed.surface, renamed: landed.renamed, unsaved })
    }

    /// groups (tools): takes away what a move has carried to another canvas, as one step that can be undone. It
    /// answers words said to the opening `turn`: `Err(None)` if another document was opened since. `seen` is the
    /// surface as it was when the things were taken up. If it is another one by now, nothing is removed, because the
    /// other canvas has what was there then, and not what a person has made of it since.
    pub fn part_with(
        &self,
        turn: u64,
        seen: &crate::stage::Surface,
        carried: &crate::transfer::Carried,
        whole: bool,
    ) -> Result<String, Option<String>> {
        let state = &mut *self.state();
        if state.turn != turn {
            return Err(None);
        }
        if state.stage.surface(&seen.id) != Some(seen) {
            return Err(Some(format!("`{}` was changed while it was being moved", seen.id)));
        }
        let edits = crate::transfer::removal(carried, whole);
        let applied = state.stage.apply_after(&state.names, &edits).map_err(Some)?;
        let lost = crate::transfer::lost(&state.stage, &applied.stage, carried);
        if !lost.is_empty() {
            return Err(Some(format!("that would also take {}, which did not cross", lost.join(", "))));
        }
        modules::chat::admit(&state.feeds, &state.stage, &applied.stage).map_err(Some)?;
        Ok(self.apply(state, applied))
    }

    /// Takes over an applied batch and reports, in words, what the assistant needs to know about it.
    fn apply(&self, state: &mut State, applied: Applied) -> String {
        state.let_go();
        state.names.keep(&applied);
        // An edit that changes nothing is not a step, and must not take away what can be redone.
        if !applied.stage.looks_like(&state.stage) {
            state.advance(applied.stage);
        }
        let saved = self.publish(state);
        // With several surfaces in view, or new things on more than one, it is not obvious where something went.
        let several = state.stage.shown.len() > 1 || applied.added.iter().any(|(s, ..)| *s != applied.added[0].0);
        let name = |(surface, n, id): &(String, u32, String)| {
            if several { format!("#{n} {id} on `{surface}`") } else { format!("#{n} {id}") }
        };
        let added: Vec<_> = applied.added.iter().map(name).collect();
        let done = if added.is_empty() { "Done.".into() } else { format!("Done. New: {}.", added.join(", ")) };
        saved.map_or_else(|problem| format!("{done} {problem}"), |()| done.clone())
    }

    /// Lets the trail be read or stepped along, with the document and the stage that are open.
    pub fn trail<T>(&self, with: impl FnOnce(&mut Trail, &str, &Stage) -> T) -> T {
        let state = &mut *self.state();
        with(&mut state.trail, &state.doc, &state.stage)
    }

    /// Tells the viewports again, after the trail changed without the view.
    pub fn retell(&self) {
        self.tell_stage(&mut self.state());
    }

    /// Puts surfaces in view. Looking around is not a change, so it leaves undo and redo alone.
    pub fn show(&self, surfaces: &[String]) -> Result<(), String> {
        let mut state = self.state();
        let show = [json!({"op": "show", "surfaces": surfaces})];
        let drafted = state.draft.as_ref().and_then(|(_, draft)| draft.apply(&show).ok());
        let shown = state.stage.apply(&show);
        if let (Err(problem), None) = (&shown, &drafted) {
            return Err(problem.clone());
        }
        state.let_go();
        match shown {
            Ok(applied) => (state.stage, state.turned_to) = (applied.stage, None),
            Err(_) => state.turned_to = drafted.map(|applied| applied.stage.shown),
        }
        state.chosen = surfaces.to_vec();
        state.turned = state.calls;
        let _ = self.publish(&mut state);
        Ok(())
    }

    /// Applies what a person did with a pointer. While `live`, later steps replace earlier ones in the same undo step.
    pub fn gesture(&self, hand: &Hand, surface: &str, id: &str, gesture: Gesture, live: bool) -> Result<(), String> {
        self.gesture_with(hand, surface, id, &[], gesture, live)
    }

    /// The same, for a move that takes the things in `with` along.
    pub fn gesture_with(
        &self,
        hand: &Hand,
        surface: &str,
        id: &str,
        with: &[String],
        gesture: Gesture,
        live: bool,
    ) -> Result<(), String> {
        let mut state = self.state();
        if hand.over.load(Relaxed) {
            return Ok(());
        }
        let goes_on = state.dragging.take_if(|drag| drag.hand.is(hand));
        if !state.hand.as_ref().is_some_and(|held| held.is(hand)) && state.take_away() {
            // What the other hand did is complete, and this drag may never be.
            let _ = self.publish(&mut state);
        }
        state.hand = Some(hand.clone());
        let (from, again) = goes_on.map_or_else(|| (state.stage.clone(), None), |drag| (drag.from, Some(drag.again)));
        // Only what really goes along was moved by hand.
        let along = from.surface(surface).map(|target| interact::along(target, id, with)).unwrap_or_default();
        let held: Vec<(String, String)> =
            [id].into_iter().chain(along).map(|id| (surface.to_owned(), id.to_owned())).collect();
        let again =
            again.unwrap_or_else(|| held.iter().filter(|one| state.held.contains(one)).cloned().collect::<Vec<_>>());
        let edits = from.surface(surface).ok_or_else(|| "that surface is gone".to_owned()).map(|target| {
            let mut edits = interact::edits(target, id, with, gesture);
            edits.iter_mut().for_each(|edit| edit["surface"] = json!(surface));
            edits
        });
        let result = edits.and_then(|edits| {
            // A gesture that means nothing here leaves it where it was last.
            if !edits.is_empty() {
                let applied = from.apply_after(&state.names, &edits)?;
                state.names.keep(&applied);
                state.stage = applied.stage;
                // Put back to where it was, it has not been moved, whatever moves around it later.
                state.held.retain(|other| again.contains(other) || !held.contains(other));
                if !state.stage.looks_like(&from) {
                    let new: Vec<_> = held.into_iter().filter(|one| !state.held.contains(one)).collect();
                    state.held.extend(new);
                }
            }
            Ok(())
        });
        state.dragging = Some(Drag { hand: hand.clone(), from, again });
        if !live {
            state.let_go();
            state.hand = None;
        }
        // The viewports are told about a problem with saving, so the gesture itself has worked.
        let _ = self.publish(&mut state);
        result
    }

    /// Ends a drag whose viewport went away before the pointer was released.
    pub fn let_go(&self, hand: &Hand) {
        let mut state = self.state();
        if !state.hand.as_ref().is_some_and(|held| held.is(hand)) {
            return;
        }
        state.hand = None;
        if state.let_go() {
            let _ = self.publish(&mut state);
        }
    }

    /// Steps back, or forward again. Returns whether there was anywhere to go.
    pub fn step(&self, back: bool) -> bool {
        let mut state = self.state();
        let state = &mut *state;
        let dropped = state.take_away();
        let (from, to) = if back { (&mut state.past, &mut state.future) } else { (&mut state.future, &mut state.past) };
        let next = from.pop();
        let steps = next.is_some();
        if let Some(stage) = next {
            to.push(std::mem::replace(&mut state.stage, stage));
        }
        if steps || dropped {
            let _ = self.publish(state);
        }
        steps
    }

    /// Tells the viewports and saves. The change stands even if it cannot be saved, but then everyone hears about it.
    fn publish(&self, state: &mut State) -> Result<(), String> {
        state.refresh_draft();
        state.stage.count_on(&state.names);
        self.tell_stage(state);
        if state.dragging.is_some() {
            return Ok(());
        }
        let Some(path) = &state.file else { return Ok(()) };
        let id = state.tag.as_deref();
        let saved = save(path, &Saved { id, stage: &state.stage });
        state.unsaved = saved.is_err();
        saved.map_err(|error| {
            let problem = format!("The canvas could not be saved: {error:#}");
            eprintln!("{problem}");
            let _ = self.viewports.send(json!({"type": "problem", "text": problem}).to_string().into());
            problem
        })
    }
}

/// groups (tools): what came of `Hub::adopt`.
#[derive(Debug, PartialEq)]
pub struct Adopted {
    /// The id the surface got on this canvas.
    pub surface: String,
    /// Surfaces that got another id than they had, old and new.
    pub renamed: Vec<(String, String)>,
    /// Why it is on the canvas and not in its file, if that is so. A move must not go on then.
    pub unsaved: Option<String>,
}

/// groups (tools): saves a document that is not open into its file, the way the open one is saved. `id` is what the
/// file says it is (`Opened::tag`). The caller holds the lock of that file.
pub(crate) fn keep(path: &Path, id: Option<&str>, stage: &Stage) -> anyhow::Result<()> {
    save(path, &Saved { id, stage })
}

/// The path with something added to its full name, so that `a.v1` and `a.v2` stay apart.
pub(crate) fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// Keeps a second canvas away from the same file, because each would overwrite what the other saved.
pub(crate) fn lock(path: &Path) -> anyhow::Result<File> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    // A file of its own, because saving replaces the canvas file.
    let beside = with_suffix(path, ".lock");
    // Its content is left alone, in case someone has a file of that name.
    let file = File::options().create(true).truncate(false).write(true).open(&beside);
    let file = file.with_context(|| format!("cannot write {}", beside.display()))?;
    // A process that is just being started holds the lock with us for a moment, and one that is ending still has it.
    let mut tries = 0..20;
    while matches!(file.try_lock(), Err(TryLockError::WouldBlock)) && tries.next().is_some() {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    file.try_lock().map_err(|error| match error {
        TryLockError::WouldBlock => {
            anyhow!("{} is open in another canvas; use --file for a different one, or --no-file", path.display())
        }
        TryLockError::Error(error) => anyhow!("cannot lock {}: {error}", beside.display()),
    })?;
    Ok(file)
}

/// What a file holds: the stage as it always was, and in the library also which document it is.
#[derive(serde::Serialize)]
struct Saved<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<&'a str>,
    #[serde(flatten)]
    stage: &'a Stage,
}

/// Writes beside the file and renames, so that a crash leaves the old or the new canvas and never half of one. It waits
/// for the disk, so that this also holds when the power fails.
fn save(path: &Path, stage: &Saved) -> anyhow::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let partial = with_suffix(path, ".partial");
    let write = || {
        // What is said to the assistant is private, so a new canvas is its owner's alone. Other permissions are kept.
        let mode = std::fs::metadata(path).map_or(0o600, |file| file.permissions().mode() & 0o777);
        let mut file = File::options().create(true).truncate(true).write(true).mode(0o600).open(&partial)?;
        file.set_permissions(Permissions::from_mode(mode))?;
        file.write_all(serde_json::to_string(stage)?.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&partial, path)?;
        // The new name is an entry in the folder, which is written on its own.
        let folder = path.parent().filter(|folder| !folder.as_os_str().is_empty()).unwrap_or(Path::new("."));
        File::open(folder)?.sync_all()
    };
    write().with_context(|| format!("writing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hub() -> Hub {
        let hub = Hub::open(None).unwrap();
        hub.edit(&[open("s"), note("s", "a")]).unwrap();
        hub
    }

    fn news(hub: &Hub) -> Vec<String> {
        hub.news(&hub.view())
    }

    fn written(call: u64, edits: &[Value]) -> Written {
        Written { call, edits: edits.to_vec(), turn: 0 }
    }

    fn open(surface: &str) -> Value {
        json!({"op": "open", "surface": surface, "module": "board"})
    }

    fn note(surface: &str, id: &str) -> Value {
        json!({"surface": surface, "kind": "note", "id": id, "text": id})
    }

    fn position(hub: &Hub) -> [f32; 2] {
        hub.stage().current().unwrap().thing("a").unwrap().pos.unwrap()
    }

    // Browser lane: a page is revealed for the tiles the canvas has, and for the canvas that is open.
    #[test]
    fn a_page_is_covered_again_when_its_last_tile_goes_and_when_another_canvas_is_opened() {
        use crate::browser::{Frame, SIZE, Setup, site};
        let hub = Hub::open(None).unwrap();
        let docs = site("docs=https://docs.example/start").unwrap();
        hub.browser.start(Setup { program: "unused".into(), sites: vec![docs] }).unwrap();
        // As a window does it: the cover comes off, and a still is kept.
        let reveal = || {
            let generation = hub.browser.change("docs", |p| (p.cover.covered = false, p.cover.generation).1).unwrap();
            let (page, kind, bytes) = ("docs".to_owned(), "image/jpeg", vec![1]);
            let still = Frame { page, generation, document: 1, n: 0, size: SIZE, live: false, kind, bytes };
            assert!(hub.browser.show(still).is_some());
        };
        let shown = || hub.browser.see("docs", |p| (!p.cover.covered, p.still.is_some())).unwrap();
        let tile = |id: &str| json!({"kind": "page", "id": id, "name": "docs"});
        hub.edit(&[json!({"op": "open", "surface": "s", "module": "board"}), tile("p"), tile("q")]).unwrap();
        reveal();
        // Whatever else changes, and one of two tiles going, leaves the page as it is.
        hub.edit(&[json!({"kind": "card", "id": "a", "title": "Form"})]).unwrap();
        hub.edit(&[json!({"op": "remove", "id": "q"})]).unwrap();
        assert_eq!(shown(), (true, true));
        // The last tile goes: covered, with nothing kept, and a tile that is made for it afterwards starts covered.
        hub.edit(&[json!({"op": "remove", "id": "p"})]).unwrap();
        assert_eq!(shown(), (false, false));
        hub.edit(&[tile("again")]).unwrap();
        assert_eq!(shown(), (false, false));
        // Undoing the tile takes it away like removing it does, and doing it again does not reveal the page.
        reveal();
        assert!(hub.step(true));
        assert_eq!(shown(), (false, false));
        assert!(hub.step(false));
        assert_eq!(shown(), (false, false));
        // Another canvas is opened that has a tile of the same page: it starts covered there.
        reveal();
        let other =
            crate::library::Opened { id: "other".into(), stage: hub.stage(), file: None, lock: None, tag: None };
        hub.switch(other).unwrap();
        assert_eq!(shown(), (false, false));
        assert!(crate::browser::tile::holds(&hub.stage(), "docs"));
    }

    #[test]
    fn a_whole_drag_is_one_undo_step() {
        let hub = hub();
        let start = position(&hub);
        let hand = Hand::default();
        for x in 1..=5 {
            hub.gesture(&hand, "s", "a", Gesture::Move([x as f32 * 10.0, 0.0]), true).unwrap();
        }
        hub.gesture(&hand, "s", "a", Gesture::Move([60.0, 0.0]), false).unwrap();
        assert_eq!(position(&hub), [60.0, 0.0]);
        assert!(hub.step(true));
        assert_eq!(position(&hub), start);
        assert!(hub.step(false));
        assert_eq!(position(&hub), [60.0, 0.0]);
    }

    #[test]
    fn the_assistant_hears_which_of_two_tasks_was_dragged() {
        for (id, there, other) in [("a", "b", "b"), ("b", "a", "a")] {
            let hub = Hub::open(None).unwrap();
            let task = |id: &str| json!({"kind": "task", "id": id, "title": id, "column": "todo"});
            let column = json!({"kind": "column", "id": "todo", "title": "To do"});
            hub.edit(&[json!({"op": "open", "surface": "s", "module": "kanban"}), column, task("a"), task("b")])
                .unwrap();
            news(&hub);
            let [x, y] = hub.stage().surface("s").unwrap().thing(there).unwrap().pos.unwrap();
            let past = if id == "a" { y + 9.0 } else { y - 9.0 };
            hub.gesture(&Hand::default(), "s", id, Gesture::Move([x, past]), false).unwrap();
            let news = news(&hub).join(" ");
            assert!(news.contains(&format!("`{id}` on")) && !news.contains(&format!("`{other}` on")), "{news}");
        }
    }

    #[test]
    fn a_task_that_was_only_touched_did_not_move() {
        let hub = Hub::open(None).unwrap();
        let task = |id: &str| json!({"kind": "task", "id": id, "title": id, "column": "todo"});
        let column = json!({"kind": "column", "id": "todo", "title": "To do"});
        let open = json!({"op": "open", "surface": "s", "module": "kanban"});
        hub.edit(&[open, column, task("a"), task("b"), task("c")]).unwrap();
        news(&hub);
        let at = |id: &str| hub.stage().surface("s").unwrap().thing(id).unwrap().pos.unwrap();
        let ([x, first], [_, second]) = (at("a"), at("b"));
        let drag = |id: &str, steps: &[f32]| {
            let hand = Hand::default();
            for (i, y) in steps.iter().enumerate() {
                hub.gesture(&hand, "s", id, Gesture::Move([x, *y]), i + 1 < steps.len()).unwrap();
            }
        };
        // It goes over another one on the way and comes back, or never leaves its place.
        for steps in [&[first - 9.0, second][..], &[second + 15.0]] {
            drag("b", steps);
            drag("a", &[second + 9.0]);
            let told = news(&hub).join(" ");
            assert!(told.contains("`a` on") && !told.contains("`b` on"), "{told}");
            drag("a", &[first - 9.0]);
            news(&hub);
        }
    }

    #[test]
    fn a_drag_that_changes_nothing_leaves_undo_and_redo_alone() {
        let hub = hub();
        let home = position(&hub);
        hub.edit(&[note("s", "b")]).unwrap();
        assert!(hub.step(true));
        let (hand, other) = (Hand::default(), Hand::default());
        for (to, live) in [([90.0, 0.0], true), (home, true), (home, false)] {
            hub.gesture(&hand, "s", "a", Gesture::Move(to), live).unwrap();
        }
        assert!(hub.step(false));
        assert_eq!(hub.stage().current().unwrap().things.len(), 2);
        // One that ends in a place that cannot be ends where it was last.
        hub.gesture(&other, "s", "a", Gesture::Move([90.0, 0.0]), true).unwrap();
        assert!(hub.gesture(&other, "s", "a", Gesture::Move([1e9, 0.0]), false).is_err());
        assert_eq!(position(&hub), [90.0, 0.0]);
        assert!(hub.watch().0[0].contains(r#""live":false"#));
        assert!(hub.step(true));
        assert_eq!(position(&hub), home);
    }

    #[test]
    fn a_drag_that_never_ended_stays_apart_from_the_next_one() {
        let hub = hub();
        hub.edit(&[json!({"kind": "note", "id": "b", "text": "b"})]).unwrap();
        let (one, other) = (Hand::default(), Hand::default());
        hub.gesture(&one, "s", "a", Gesture::Move([500.0, 0.0]), true).unwrap();
        hub.gesture(&other, "s", "b", Gesture::Move([900.0, 0.0]), true).unwrap();
        // The first hand has nothing in it any more.
        hub.gesture(&one, "s", "a", Gesture::Move([700.0, 0.0]), true).unwrap();
        hub.let_go(&one);
        assert!(hub.watch().0[0].contains("\"live\":true"), "the drag of b goes on");
        hub.let_go(&other);
        assert!(hub.watch().0[0].contains("\"live\":false"));
        hub.step(true);
        assert_eq!(position(&hub), [500.0, 0.0]);
    }

    #[test]
    fn a_page_learns_what_things_are_called_but_not_links() {
        let hub = hub();
        let link = json!({"kind": "link", "id": "pull", "from": "a", "to": "b", "label": "pulls"});
        hub.edit(&[json!({"kind": "note", "id": "b", "text": "Moon"}), link]).unwrap();
        let message: serde_json::Value = serde_json::from_str(&hub.watch().0[0]).unwrap();
        let names = message["shown"][0]["names"].as_object().unwrap();
        assert_eq!(names["b"], "Moon");
        assert!(names.contains_key("a") && !names.contains_key("pull"));
    }

    #[test]
    fn a_chart_and_its_embed_are_one_step_and_a_page_learns_what_the_embed_shows() {
        let hub = hub();
        let batch = [
            json!({"op": "open", "surface": "spend", "module": "chart", "title": "Spending"}),
            json!({"kind": "series", "id": "costs", "values": {"Rent": 900}}),
            open("s"),
            json!({"kind": "embed", "id": "e", "source": "spend"}),
        ];
        assert_eq!(hub.edit(&batch).unwrap(), "Done. New: #1 costs on `spend`, #2 e on `s`.");
        let message: serde_json::Value = serde_json::from_str(&hub.watch().0[0]).unwrap();
        let shown = &message["shown"][0];
        assert_eq!(shown["embeds"], json!({"e": "spend"}));
        assert_eq!(shown["names"]["e"], "Spending");
        // Without a title the frame says the id of what it shows, so that is what the embed is called.
        hub.edit(&[json!({"op": "open", "surface": "spend", "title": ""}), json!({"op": "show", "surfaces": ["s"]})])
            .unwrap();
        let message: serde_json::Value = serde_json::from_str(&hub.watch().0[0]).unwrap();
        assert_eq!(message["shown"][0]["names"]["e"], "spend");
        assert!(hub.step(true));
        let composed = |n: &serde_json::Value| n["key"].as_str().is_some_and(|key| key.starts_with("e/"));
        assert!(shown["scene"]["nodes"].as_array().unwrap().iter().any(composed));
        assert!(hub.step(true));
        assert!(hub.stage().surface("spend").is_none() && hub.stage().current().unwrap().thing("e").is_none());
        assert!(hub.step(false));
        assert!(hub.stage().surface("spend").is_some() && hub.stage().current().unwrap().thing("e").is_some());
    }

    #[test]
    fn two_hands_never_share_a_drag() {
        let hub = hub();
        let home = position(&hub);
        let (one, other) = (Hand::default(), Hand::default());
        let to = |hand: &Hand, x: f32, live| hub.gesture(hand, "s", "a", Gesture::Move([x, 0.0]), live).unwrap();
        to(&one, 50.0, true);
        to(&other, 90.0, true);
        hub.let_go(&one);
        assert!(hub.watch().0[0].contains("\"live\":true"));
        to(&other, 130.0, false);
        let mut seen = vec![position(&hub)];
        while seen.last() != Some(&home) && hub.step(true) {
            seen.push(position(&hub));
        }
        assert_eq!(seen, [[130.0, 0.0], [50.0, 0.0], home]);
    }

    #[test]
    fn what_was_undone_while_it_was_held_stays_undone() {
        let hub = hub();
        let home = position(&hub);
        let hand = Hand::default();
        hub.gesture(&hand, "s", "a", Gesture::Move([90.0, 0.0]), true).unwrap();
        assert!(hub.step(true));
        hub.gesture(&hand, "s", "a", Gesture::Move([90.0, 0.0]), false).unwrap();
        assert_eq!(position(&hub), home);
        assert!(hub.step(false));
        assert_eq!(position(&hub), [90.0, 0.0]);
        // What someone else changes meanwhile takes nothing out of the hand.
        let hand = Hand::default();
        hub.gesture(&hand, "s", "a", Gesture::Move([100.0, 0.0]), true).unwrap();
        hub.edit(&[note("s", "b")]).unwrap();
        hub.gesture(&hand, "s", "a", Gesture::Move([110.0, 0.0]), false).unwrap();
        assert_eq!(position(&hub), [110.0, 0.0]);
        assert_eq!(hub.stage().current().unwrap().things.len(), 2);
    }

    #[test]
    fn whatever_ends_a_drag_it_is_saved() {
        let folder = std::env::temp_dir().join(format!("gruve-canvas-drag-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let file = folder.join("canvas.json");
        for ending in 0..4 {
            let _ = std::fs::remove_file(&file);
            let hub = Hub::open(Some(file.clone())).unwrap();
            hub.edit(&[open("s"), json!({"kind": "note", "id": "a", "text": "a", "at": [0, 0]}), note("s", "b")])
                .unwrap();
            let (hand, other) = (Hand::default(), Hand::default());
            hub.gesture(&hand, "s", "a", Gesture::Move([90.0, 0.0]), true).unwrap();
            match ending {
                0 => assert!(!hub.step(false)),
                1 => {
                    // Refused while the drag goes on, until the page is closed.
                    hub.show(&["gone".into()]).unwrap_err();
                    hub.let_go(&hand);
                }
                2 => {
                    hub.gesture(&other, "s", "b", Gesture::Move([1e9, 0.0]), true).unwrap_err();
                    hub.let_go(&hand);
                    hub.let_go(&other);
                }
                _ => hub.show(&["s".into()]).unwrap(),
            }
            assert!(hub.watch().0[0].contains("\"live\":false"), "{ending}");
            drop(hub);
            assert_eq!(position(&Hub::open(Some(file.clone())).unwrap()), [90.0, 0.0], "{ending}");
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_drag_that_another_hand_ends_is_saved_before_the_other_one_ends() {
        let folder = std::env::temp_dir().join(format!("gruve-canvas-hands-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let file = folder.join("canvas.json");
        let hub = Hub::open(Some(file.clone())).unwrap();
        hub.edit(&[open("s"), json!({"kind": "note", "id": "a", "text": "a", "at": [0, 0]})]).unwrap();
        let (one, other) = (Hand::default(), Hand::default());
        hub.gesture(&one, "s", "a", Gesture::Move([90.0, 0.0]), true).unwrap();
        hub.gesture(&other, "s", "a", Gesture::Move([130.0, 0.0]), true).unwrap();
        hub.gesture(&one, "s", "a", Gesture::Move([95.0, 0.0]), false).unwrap();
        // The process is gone before the other hand lets go.
        drop(hub);
        assert_eq!(position(&Hub::open(Some(file)).unwrap()), [90.0, 0.0]);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_drag_undone_after_an_edit_in_the_middle_stays_undone() {
        let hub = hub();
        let home = position(&hub);
        let hand = Hand::default();
        hub.gesture(&hand, "s", "a", Gesture::Move([90.0, 0.0]), true).unwrap();
        hub.edit(&[note("s", "b")]).unwrap();
        // The edit alone does not take it out of the hand.
        hub.gesture(&hand, "s", "a", Gesture::Move([95.0, 0.0]), true).unwrap();
        hub.edit(&[note("s", "c")]).unwrap();
        for _ in 0..4 {
            assert!(hub.step(true));
        }
        assert_eq!(position(&hub), home);
        hub.gesture(&hand, "s", "a", Gesture::Move([98.0, 0.0]), false).unwrap();
        assert_eq!(position(&hub), home);
        assert!(hub.step(false), "it can still be redone");
    }

    #[test]
    fn undo_stops_at_the_beginning() {
        let hub = hub();
        assert!(hub.step(true));
        assert!(!hub.step(true));
        assert!(hub.stage().surfaces.is_empty());
    }

    #[test]
    fn looking_at_another_surface_keeps_what_can_be_redone() {
        let hub = hub();
        hub.edit(&[json!({"op": "open", "surface": "t", "module": "board"})]).unwrap();
        hub.edit(&[json!({"kind": "note", "id": "b", "text": "b"})]).unwrap();
        hub.step(true);
        hub.show(&["s".into()]).unwrap();
        assert_eq!(hub.stage().shown, ["s"]);
        assert!(hub.step(false));
        assert!(hub.stage().surface("t").unwrap().thing("b").is_some());
    }

    #[test]
    fn the_report_names_the_surface_when_several_are_in_view() {
        let hub = hub();
        hub.edit(&[json!({"op": "open", "surface": "t", "module": "board"})]).unwrap();
        hub.show(&["s".into(), "t".into()]).unwrap();
        assert_eq!(hub.edit(&[json!({"kind": "note", "id": "b", "text": "b"})]).unwrap(), "Done. New: #2 b on `s`.");
    }

    #[test]
    fn an_edit_that_changes_nothing_is_not_a_step() {
        let hub = hub();
        hub.edit(&[json!({"op": "set", "id": "a", "color": "sky"})]).unwrap();
        hub.step(true);
        hub.edit(&[json!({"op": "set", "id": "a", "text": "a"})]).unwrap();
        assert!(hub.step(false));
        assert_eq!(hub.stage().current().unwrap().thing("a").unwrap().text("color"), "sky");
    }

    #[test]
    fn undo_does_not_free_a_number_for_something_else() {
        let hub = hub();
        hub.edit(&[json!({"kind": "note", "id": "b", "text": "b"})]).unwrap();
        hub.step(true);
        assert_eq!(hub.edit(&[json!({"kind": "note", "id": "c", "text": "c"})]).unwrap(), "Done. New: #3 c.");
    }

    #[test]
    fn viewports_hear_about_every_change() {
        let hub = hub();
        let (now, mut later) = hub.watch();
        assert!(now[0].contains("\"thing\":\"a\""));
        assert_eq!(hub.edit(&[json!({"kind": "note", "id": "b", "text": "b"})]).unwrap(), "Done. New: #2 b.");
        assert!(later.try_recv().unwrap().contains("\"thing\":\"b\""));
    }

    #[test]
    fn a_draft_is_shown_but_neither_kept_nor_undone() {
        let hub = hub();
        let (_, mut later) = hub.watch();
        let edits =
            [json!({"kind": "note", "id": "b", "text": "b"}), json!({"kind": "link", "from": "a", "to": "soon"})];
        let call = hub.begin();
        hub.draft(vec![written(call, &edits[..1])]);
        assert!(later.try_recv().unwrap().contains("\"thing\":\"b\""));
        // An edit that cannot work yet leaves the last good picture.
        hub.draft(vec![written(call, &edits)]);
        assert!(later.try_recv().unwrap().contains("\"thing\":\"b\""));
        assert!(hub.stage().current().unwrap().thing("b").is_none());
        assert!(hub.paint(&written(call, &edits), vec![]).is_err());
        assert!(!later.try_recv().unwrap().contains("\"thing\":\"b\""));
        assert!(hub.step(true) && !hub.step(true));
    }

    #[test]
    fn a_number_that_was_seen_in_a_failed_draft_is_not_given_to_another_thing() {
        let hub = hub();
        let edits = [note("s", "b"), json!({"op": "?", "surface": "s"})];
        let call = hub.begin();
        hub.draft(vec![written(call, &edits[..1])]);
        hub.draft(vec![written(call, &edits)]);
        assert_eq!(hub.picture().current().unwrap().thing("b").unwrap().n, 2);
        assert!(hub.paint(&written(call, &edits), vec![]).is_err());
        assert_eq!(hub.edit(&[note("s", "c")]).unwrap(), "Done. New: #3 c.");
        // The same if the person stops it, or while it is still being written.
        hub.draft(vec![written(hub.begin(), &[note("s", "d")])]);
        hub.draft(vec![]);
        assert_eq!(hub.edit(&[note("s", "e")]).unwrap(), "Done. New: #5 e.");
        let late = written(hub.begin(), &[note("s", "f")]);
        hub.draft(vec![late.clone()]);
        assert_eq!(hub.edit(&[note("s", "g")]).unwrap(), "Done. New: #7 g.");
        assert_eq!(hub.paint(&late, vec![]).unwrap(), "Done. New: #6 f.");
        // The second attempt is about the same things.
        assert_eq!(hub.edit(&[note("s", "b")]).unwrap(), "Done. New: #2 b.");
        let mut board = written(hub.begin(), &[open("t"), note("t", "x"), note("t", "y")]);
        hub.draft(vec![board.clone()]);
        hub.draft(vec![]);
        board.edits.swap(1, 2);
        assert_eq!(hub.paint(&board, vec![]).unwrap(), "Done. New: #2 y, #1 x.");
    }

    #[test]
    fn what_a_draft_has_shown_keeps_its_number_whatever_becomes_of_it() {
        let last = |hub: &Hub| hub.edit(&[note("s", "z")]).unwrap();
        // It closes the surface after all: it is stopped, or it succeeds and is undone, or someone edits meanwhile.
        for what in ["stop", "undo", "meanwhile"] {
            let hub = hub();
            let mut call = written(hub.begin(), &[note("s", "b")]);
            hub.draft(vec![call.clone()]);
            call.edits.push(json!({"op": "close", "surface": "s"}));
            hub.draft(vec![call.clone()]);
            match what {
                "stop" => hub.draft(vec![]),
                "undo" => {
                    hub.paint(&call, vec![]).unwrap();
                    assert!(hub.step(true));
                }
                _ => {}
            }
            assert_eq!(last(&hub), "Done. New: #3 z.", "{what}");
        }
        // Undo takes away what it builds on.
        let hub = hub();
        hub.edit(&[note("s", "b")]).unwrap();
        let call =
            written(hub.begin(), &[json!({"op": "set", "surface": "s", "id": "b", "text": "x"}), note("s", "c")]);
        hub.draft(vec![call.clone()]);
        assert!(hub.step(true));
        assert!(hub.paint(&call, vec![]).is_err());
        assert_eq!(last(&hub), "Done. New: #4 z.");
        // A call from before it turns up late.
        let early = written(hub.begin(), &[open("t"), note("t", "early")]);
        hub.draft(vec![written(hub.begin(), &[open("t"), note("t", "later")])]);
        assert_eq!(hub.paint(&early, vec![]).unwrap(), "Done. New: #2 early.");
    }

    #[test]
    fn a_thing_without_an_id_stays_the_same_until_its_call_is_done() {
        let hub = hub();
        let nameless = json!({"surface": "s", "kind": "note", "text": "x"});
        let wrong = written(hub.begin(), &[json!({"op": "set", "surface": "s", "id": "missing"})]);
        let right = written(hub.begin(), &[nameless.clone(), nameless.clone()]);
        hub.draft(vec![wrong.clone(), right.clone()]);
        assert!(hub.paint(&wrong, vec![right.clone()]).is_err());
        assert!(hub.edit(&[note("s", "c"), json!({"op": "?", "surface": "s"})]).is_err());
        assert_eq!(hub.edit(std::slice::from_ref(&nameless)).unwrap(), "Done. New: #4 note-4.");
        assert_eq!(hub.paint(&right, vec![]).unwrap(), "Done. New: #2 note-2, #3 note-3.");
        assert_eq!(hub.edit(&[nameless]).unwrap(), "Done. New: #5 note-5.");
    }

    #[test]
    fn what_comes_and_goes_at_once_is_not_a_step() {
        let hub = hub();
        hub.edit(&[open("last")]).unwrap();
        hub.show(&["s".into()]).unwrap();
        hub.edit(&[note("s", "x")]).unwrap();
        assert!(hub.step(true));
        hub.edit(&[open("t"), json!({"op": "close", "surface": "t"})]).unwrap();
        assert_eq!(hub.view(), ["s"]);
        assert!(hub.step(false));
        hub.edit(&[note("s", "b"), json!({"op": "remove", "surface": "s", "id": "b"})]).unwrap();
        assert_eq!(hub.edit(&[note("s", "c")]).unwrap(), "Done. New: #4 c.");
    }

    #[test]
    fn a_call_that_makes_no_sense_is_only_refused() {
        let hub = hub();
        let call = hub.begin();
        hub.draft(vec![written(call, &[json!({"surface": "s", "kind": "note", "text": "x"})])]);
        assert!(hub.paint(&written(call, &[json!("oops")]), vec![]).unwrap_err().contains("an edit is an object"));
    }

    #[test]
    fn a_surface_that_someone_else_opened_is_news_even_after_the_assistant_used_it() {
        let hub = hub();
        news(&hub);
        hub.edit(&[open("t"), note("t", "script")]).unwrap();
        hub.paint(&written(hub.begin(), &[open("t"), note("t", "model")]), vec![]).unwrap();
        let news = news(&hub).join("\n");
        assert!(news.contains("New to you.") && news.contains("script"), "{news}");
        // The same for a thing.
        hub.edit(&[note("t", "other")]).unwrap();
        let set = json!({"op": "set", "surface": "t", "id": "other", "text": "changed"});
        hub.paint(&written(hub.begin(), &[set]), vec![]).unwrap();
        assert!(hub.news(&hub.view())[0].contains("The person added on `t`"));
    }

    #[test]
    fn nothing_is_described_twice() {
        let hub = hub();
        hub.edit(&[open("t")]).unwrap();
        news(&hub);
        hub.edit(&[json!({"op": "close", "surface": "s"})]).unwrap();
        news(&hub);
        assert!(hub.step(true));
        hub.show(&["s".into()]).unwrap();
        assert_eq!(news(&hub).iter().filter(|text| text.contains("#1")).count(), 1);
    }

    #[test]
    fn a_call_that_fails_leaves_the_others_their_numbers() {
        let hub = hub();
        let wrong = written(hub.begin(), &[note("s", "b"), json!({"op": "?", "surface": "s"})]);
        let right = written(hub.begin(), &[note("s", "c")]);
        hub.draft(vec![wrong.clone(), right.clone()]);
        assert!(hub.paint(&wrong, vec![right.clone()]).is_err());
        assert_eq!(hub.picture().current().unwrap().thing("c").unwrap().n, 3);
        assert_eq!(hub.paint(&right, vec![]).unwrap(), "Done. New: #3 c.");
    }

    #[test]
    fn a_call_that_fails_leaves_the_picture_to_the_others() {
        let hub = hub();
        let wrong = written(hub.begin(), &[json!({"op": "remove", "surface": "s", "id": "gone"})]);
        // The second one has only just begun.
        let mut second = written(hub.begin(), &[]);
        assert!(hub.paint(&wrong, vec![second.clone()]).is_err());
        assert_eq!(hub.view(), ["s"]);
        second.edits.push(note("s", "b"));
        hub.draft(vec![wrong.clone(), second.clone()]);
        assert!(hub.paint(&wrong, vec![second]).is_err());
        assert!(hub.picture().current().unwrap().thing("b").is_some());
    }

    #[test]
    fn a_draft_follows_what_the_person_changes_meanwhile() {
        let hub = hub();
        hub.edit(&[json!({"kind": "note", "id": "b", "text": "b"})]).unwrap();
        hub.draft(vec![written(hub.begin(), &[note("s", "c")])]);
        assert!(hub.step(true));
        let picture = hub.picture();
        let has = |id| picture.current().unwrap().thing(id).is_some();
        assert!(has("a") && !has("b") && has("c"));
    }

    #[test]
    fn a_person_who_turns_away_from_a_draft_stays_there() {
        let hub = hub();
        let call = hub.begin();
        hub.draft(vec![written(call, &[open("t")])]);
        assert_eq!(hub.view(), ["t"]);
        hub.show(&["s".into()]).unwrap();
        assert_eq!(hub.view(), ["s"]);
        hub.draft(vec![written(call, &[open("t"), note("t", "b")])]);
        assert_eq!(hub.view(), ["s"]);
        // They can also come back to it, although it is only a draft.
        hub.show(&["t".into()]).unwrap();
        assert_eq!(hub.view(), ["t"]);
        hub.show(&["s".into()]).unwrap();
        let report = hub.paint(&written(call, &[open("t"), note("t", "b")]), vec![]).unwrap();
        assert!(report.ends_with("The view stays with the person, who turned to `s`."), "{report}");
        assert_eq!(hub.view(), ["s"]);
        assert_eq!(hub.stage().surface("t").unwrap().things.len(), 1);
    }

    #[test]
    fn a_person_can_turn_to_any_of_several_drafts() {
        let hub = hub();
        let calls = ["t", "u"].map(|surface| written(hub.begin(), &[open(surface)]));
        hub.draft(calls.to_vec());
        assert_eq!(hub.view(), ["u"]);
        for surface in ["s", "t", "u", "t"] {
            hub.show(&[surface.into()]).unwrap();
            assert_eq!(hub.view(), [surface]);
        }
        let report = hub.paint(&calls[0], calls[1..].to_vec()).unwrap();
        assert!(report.ends_with("The view stays with the person, who turned to `t`."), "{report}");
        assert_eq!(hub.view(), ["t"]);
        hub.paint(&calls[1], vec![]).unwrap();
        assert_eq!(hub.view(), ["t"]);
        // Once it is withdrawn, they are back where they were.
        let call = written(hub.begin(), &[open("v")]);
        hub.draft(vec![call]);
        hub.show(&["v".into()]).unwrap();
        hub.draft(vec![]);
        assert_eq!(hub.view(), ["t"]);
    }

    #[test]
    fn the_view_does_not_stay_with_a_surface_that_is_closed() {
        let hub = hub();
        let call = hub.begin();
        hub.show(&["s".into()]).unwrap();
        let report = hub.paint(&written(call, &[open("c"), json!({"op": "close", "surface": "s"})]), vec![]).unwrap();
        assert_eq!((report.as_str(), hub.view()), ("Done.", vec!["c".to_owned()]));
    }

    #[test]
    fn what_is_begun_after_the_person_turned_comes_into_view() {
        let hub = hub();
        hub.edit(&[open("u"), json!({"op": "show", "surfaces": ["s"]})]).unwrap();
        // Whether the call before it works out makes no difference.
        for (n, broken) in [(1, false), (2, true)] {
            hub.show(&["u".into()]).unwrap();
            let first =
                written(hub.begin(), &[open(&format!("t{n}")), json!({"op": if broken { "?" } else { "tidy" }})]);
            hub.draft(vec![first.clone()]);
            hub.show(&["s".into()]).unwrap();
            let second = written(hub.begin(), &[open(&format!("v{n}"))]);
            hub.draft(vec![first.clone(), second.clone()]);
            assert_eq!(hub.view(), [format!("v{n}")]);
            assert_eq!(hub.paint(&first, vec![second.clone()]).is_err(), broken);
            assert_eq!(hub.stage().shown, ["s"]);
            hub.paint(&second, vec![]).unwrap();
            assert_eq!(hub.view(), [format!("v{n}")]);
        }
    }

    #[test]
    fn words_come_with_what_the_person_saw() {
        let hub = hub();
        hub.edit(&[open("t"), note("t", "b")]).unwrap();
        news(&hub);
        assert_eq!(news(&hub), ["The person sees `t`."]);
        hub.draft(vec![written(hub.begin(), &[open("u")])]);
        assert_eq!(news(&hub), ["You are still painting `u`.", "The person sees `u`."]);
        hub.draft(vec![]);
        let view = hub.view();
        hub.edit(&[json!({"op": "close", "surface": "t"})]).unwrap();
        assert_eq!(
            hub.news(&view),
            ["The person closed surface `t`.", "The person said this about a surface `t` that is gone."]
        );
        hub.draft(vec![written(hub.begin(), &[json!({"op": "close", "surface": "s"})])]);
        assert_eq!(news(&hub), ["The person sees an empty canvas."]);
    }

    #[test]
    fn words_never_reach_a_surface_they_are_not_about() {
        let hub = hub();
        let anew = [json!({"op": "close", "surface": "s"}), open("s2"), note("s2", "b")];
        let call = hub.begin();
        hub.paint(&written(call, &anew), vec![]).unwrap();
        news(&hub);
        let view = hub.view();
        // They say "remove number one", and undo while the assistant is at it.
        let removal = [json!({"op": "remove", "surface": "s2", "id": "#1"})];
        let removal = written(hub.begin(), &removal);
        hub.draft(vec![removal.clone()]);
        assert!(hub.step(true));
        assert!(hub.paint(&removal, vec![]).unwrap_err().contains("no surface `s2`"));
        assert_eq!(hub.stage().surface("s").unwrap().things.len(), 1);
        assert_eq!(hub.news(&view).last().unwrap(), "The person said this about a surface `s2` that is gone.");
        // Redo can bring it back, so nothing else takes its id.
        assert!(hub.edit(&[open("s2")]).unwrap_err().contains("`s2` was closed"));
        assert!(hub.step(false));
        assert_eq!(hub.view(), ["s2"]);
    }

    #[test]
    fn a_hidden_surface_is_told_when_it_comes_into_view() {
        let hub = hub();
        hub.edit(&[json!({"op": "open", "surface": "t", "module": "board"})]).unwrap();
        assert!(!news(&hub).concat().contains("note text:\"a\""));
        assert_eq!(news(&hub), ["The person sees `t`."]);
        hub.show(&["s".into()]).unwrap();
        assert!(news(&hub).concat().contains("note text:\"a\""));
        assert_eq!(news(&hub), ["The person sees `s`."]);
    }

    fn another(title: &str) -> Opened {
        let stage =
            crate::stage::tests::stage(json!([{"op": "open", "surface": "o", "module": "board", "title": title}]));
        Opened { id: "other".into(), stage, file: None, lock: None, tag: Some("other".into()) }
    }

    #[test]
    fn every_picture_names_its_document_and_none_has_the_number_of_an_earlier_one() {
        let hub = hub();
        let mut later = hub.watch().1;
        let mut seen = Vec::new();
        let mut pictures = |seen: &mut Vec<(String, u64)>| {
            let messages = std::iter::from_fn(|| later.try_recv().ok());
            let stages = messages.map(|message| serde_json::from_str::<Value>(&message).unwrap());
            let stages = stages.filter(|message| message["type"] == "stage");
            seen.extend(
                stages.map(|stage| (stage["doc"].as_str().unwrap().to_owned(), stage["rev"].as_u64().unwrap())),
            );
        };
        hub.edit(&[note("s", "b")]).unwrap();
        hub.draft(vec![written(hub.begin(), &[note("s", "c")])]);
        hub.draft(vec![]);
        hub.switch(another("Other")).unwrap();
        hub.edit(&[note("o", "d")]).unwrap();
        pictures(&mut seen);
        let docs: Vec<_> = seen.iter().map(|(doc, _)| doc.as_str()).collect();
        assert_eq!(docs, ["main", "main", "main", "other", "other"]);
        assert!(seen.windows(2).all(|pair| pair[0].1 < pair[1].1), "{seen:?}");
        // A page that comes later is told the same as the last one.
        let now: Value = serde_json::from_str(&hub.watch().0[0]).unwrap();
        assert_eq!((now["doc"].as_str().unwrap(), now["rev"].as_u64().unwrap()), (seen[4].0.as_str(), seen[4].1));
        assert_eq!(hub.doc(), seen[4]);
    }

    #[test]
    fn words_are_taken_for_a_document_together_with_its_opening() {
        let hub = hub();
        assert_eq!(
            (hub.said_to(Some("main")), hub.said_to(None), hub.said_to(Some("other"))),
            (Some(0), Some(0), None)
        );
        hub.switch(another("Other")).unwrap();
        assert_eq!(
            (hub.said_to(Some("main")), hub.said_to(None), hub.said_to(Some("other"))),
            (None, Some(1), Some(1))
        );
        // The same document, opened again, is another opening: what was accepted before does not count for it.
        hub.switch(Opened { id: "main".into(), ..another("Main") }).unwrap();
        assert_eq!(hub.said_to(Some("main")), Some(2));
    }

    #[test]
    fn another_canvas_is_looked_at_by_the_model_that_was_running() {
        let hub = hub();
        hub.learn(|session| session.thinking = Some("high".into()));
        hub.switch(another("Other")).unwrap();
        assert_eq!(hub.session().thinking.as_deref(), Some("high"));
    }

    #[test]
    fn what_answers_words_for_another_canvas_is_not_painted_on_this_one() {
        let hub = hub();
        let said_to = |turn: u64, edits: &[Value]| Written { turn, ..written(hub.begin(), edits) };
        let before = hub.turn();
        hub.draft(vec![said_to(before, &[note("s", "b")])]);
        hub.switch(another("Other")).unwrap();
        assert_ne!(hub.turn(), before);
        // It goes on writing, and begins new calls for the same words, and none of that shows or is carried out,
        // however often it tries.
        for _ in 0..2 {
            let late = said_to(before, &[open("s"), note("s", "b")]);
            hub.draft(vec![late.clone()]);
            assert_eq!(hub.picture(), hub.stage());
            let refused = hub.paint(&late, vec![]).unwrap_err();
            assert!(refused.contains("another canvas, `Other`,"), "{refused}");
            assert!(refused.contains("unless the person asks again"), "{refused}");
            assert!(hub.stage().surface("s").is_none());
        }
        // What answers words that were said to this canvas is painted, also if nothing was begun since it was opened.
        let meant = Written { call: 1, ..said_to(hub.turn(), &[note("o", "c")]) };
        hub.draft(vec![meant.clone()]);
        assert_ne!(hub.picture(), hub.stage());
        hub.paint(&meant, vec![]).unwrap();
        assert_eq!(hub.stage().current().unwrap().things.len(), 1);
        // What it still writes for the canvas that was put away does not come back as a draft behind that.
        let more = Written { call: 2, ..said_to(hub.turn(), &[note("o", "e")]) };
        hub.paint(&more, vec![said_to(before, &[open("s"), note("s", "b")])]).unwrap();
        assert_eq!(hub.picture(), hub.stage());
        let wrong = Written { call: 3, ..said_to(hub.turn(), &[json!({"op": "nonsense"})]) };
        hub.draft(vec![Written { call: 3, ..said_to(hub.turn(), &[note("o", "f")]) }]);
        assert_ne!(hub.picture(), hub.stage());
        hub.paint(&wrong, vec![said_to(before, &[open("s")])]).unwrap_err();
        assert_eq!(hub.picture(), hub.stage());
        // The first canvas again is another opening of it: what was said to it before is still not for now.
        hub.switch(Opened { id: "main".into(), ..another("Main") }).unwrap();
        hub.paint(&said_to(before, &[note("o", "d")]), vec![]).unwrap_err();
    }

    #[test]
    fn a_canvas_that_cannot_be_saved_is_not_put_away() {
        let folder = std::env::temp_dir().join(format!("gruve-canvas-unkept-{}", std::process::id()));
        let hub = Hub::open(Some(folder.join("canvas.json"))).unwrap();
        // A folder in the place of the file makes saving fail, whoever runs the test.
        std::fs::create_dir_all(folder.join("canvas.json")).unwrap();
        hub.edit(&[open("s"), note("s", "a")]).unwrap();
        let refused = hub.switch(another("Other")).unwrap_err();
        assert!(refused.starts_with("The canvas could not be saved"), "{refused}");
        assert_eq!((hub.doc().0.as_str(), hub.stage().surfaces.len()), ("main", 1));
        // Once it can be saved, it is, and then the other one comes.
        std::fs::remove_dir(folder.join("canvas.json")).unwrap();
        hub.switch(another("Other")).unwrap();
        assert_eq!(hub.doc().0, "other");
        assert!(std::fs::read_to_string(folder.join("canvas.json")).unwrap().contains("\"a\""));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_assistant_hears_once_that_another_canvas_was_opened() {
        let hub = hub();
        news(&hub);
        assert!(!hub.has_news(&hub.view()));
        hub.switch(another("Other")).unwrap();
        assert!(hub.has_news(&hub.view()));
        let heard = news(&hub);
        assert_eq!(heard[0], "The person opened another canvas, `Other`.");
        assert!(heard.concat().contains("board"), "{heard:?}");
        assert_eq!(news(&hub), ["The person sees `o`."]);
        // The other canvas is put away with all that belonged to it.
        assert!(!hub.step(true));
        // An opening that the assistant made itself, with its tool, is no news of what the person did.
        hub.switch(Opened { id: "third".into(), ..another("Third") }).unwrap();
        hub.led(hub.turn() - 1);
        assert!(news(&hub).concat().contains("The person opened another canvas, `Third`."));
        hub.switch(another("Other")).unwrap();
        hub.led(hub.turn());
        let heard = news(&hub);
        assert!(!heard.concat().contains("opened another canvas") && heard.concat().contains("board"), "{heard:?}");
    }

    #[test]
    fn a_lock_keeps_to_its_own_canvas_and_harms_no_file() {
        let folder = std::env::temp_dir().join(format!("gruve-canvas-lock-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a.v1.lock"), "precious").unwrap();
        let _one = Hub::open(Some(folder.join("a.v1"))).unwrap();
        let _two = Hub::open(Some(folder.join("a.v2"))).unwrap();
        assert_eq!(std::fs::read_to_string(folder.join("a.v1.lock")).unwrap(), "precious");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn asking_again_for_what_a_scene_is_set_to_reaches_the_viewports() {
        let hub = Hub::open(None).unwrap();
        let scene = |edit: Value| {
            let mut all = json!({"op": "open", "surface": "s"});
            all.as_object_mut().unwrap().extend(edit.as_object().unwrap().clone());
            all
        };
        hub.edit(&[scene(json!({"module": "space", "turn": "yes", "view": "front"}))]).unwrap();
        let mut later = hub.watch().1;
        let mut heard = |edits: &[Value]| {
            hub.paint(&written(hub.begin(), edits), vec![]).unwrap();
            let messages = std::iter::from_fn(|| later.try_recv().ok());
            messages.map(|message| serde_json::from_str::<Value>(&message).unwrap()).find(|m| m["type"] == "aim")
        };
        let aim = |side: bool| Some(json!({"type": "aim", "surface": "s", "side": side}));
        assert_eq!(heard(&[scene(json!({"turn": "yes"}))]), aim(false));
        assert_eq!(heard(&[scene(json!({"turn": "yes", "view": "front"}))]), aim(true));
        // This is about something else, and must not take away what the person has turned to.
        assert_eq!(heard(&[scene(json!({"title": "House"}))]), None);
        assert_eq!(heard(&[scene(json!({"turn": "yes"})), json!({"op": "open", "surface": "s", "title": "A"})]), None);
    }

    #[test]
    fn a_change_that_cannot_be_saved_says_so() {
        let folder = std::env::temp_dir().join(format!("gruve-canvas-unsaved-{}", std::process::id()));
        let hub = Hub::open(Some(folder.join("canvas.json"))).unwrap();
        // A folder in the place of the file makes saving fail, whoever runs the test.
        std::fs::create_dir_all(folder.join("canvas.json")).unwrap();
        let mut later = hub.watch().1;
        let report = hub.edit(&[json!({"op": "open", "surface": "s", "module": "board"})]).unwrap();
        assert!(report.starts_with("Done. The canvas could not be saved"), "{report}");
        assert!(later.try_recv().unwrap().contains("\"type\":\"stage\""));
        assert!(later.try_recv().unwrap().contains("\"type\":\"problem\""));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn saving_keeps_the_permissions_and_a_new_canvas_is_private() {
        let folder = std::env::temp_dir().join(format!("gruve-canvas-private-{}", std::process::id()));
        let file = folder.join("canvas.json");
        let hub = Hub::open(Some(file.clone())).unwrap();
        let mode = || std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        hub.edit(&[open("s")]).unwrap();
        assert_eq!(mode(), 0o600);
        for chosen in [0o640, 0o400] {
            std::fs::set_permissions(&file, Permissions::from_mode(chosen)).unwrap();
            hub.edit(&[note("s", "a")]).unwrap();
            hub.edit(&[json!({"op": "remove", "id": "a"})]).unwrap();
            assert_eq!(mode(), chosen);
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_saved_canvas_comes_back_and_a_damaged_one_is_left_alone() {
        let path = std::env::temp_dir().join(format!("gruve-canvas-test-{}", std::process::id())).join("canvas.json");
        let hub = Hub::open(Some(path.clone())).unwrap();
        hub.edit(&[json!({"op": "open", "surface": "s", "module": "board", "title": "Kept"})]).unwrap();
        assert!(Hub::open(Some(path.clone())).is_err(), "only one canvas at a time");
        let stage = hub.stage();
        drop(hub);
        let kept = |stage: &Stage| serde_json::to_string(stage).unwrap();
        assert_eq!(kept(&Hub::open(Some(path.clone())).unwrap().stage()), kept(&stage));
        std::fs::write(&path, "{").unwrap();
        assert!(Hub::open(Some(path.clone())).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn several_things_moved_together_are_one_undo_step_and_all_were_held() {
        let hub = hub();
        hub.edit(&[note("s", "b"), note("s", "c"), note("s", "d")]).unwrap();
        let at = |id: &str| hub.stage().current().unwrap().thing(id).unwrap().pos.unwrap();
        let start = ["a", "b", "c", "d"].map(at);
        // A name that means nothing here goes along with nothing, and was not held.
        let (hand, with) = (Hand::default(), ["b".to_owned(), "nobody".to_owned(), "c".to_owned()]);
        for step in 1..=4 {
            let to = [start[0][0] + step as f32 * 25.0, start[0][1]];
            hub.gesture_with(&hand, "s", "a", &with, Gesture::Move(to), step < 4).unwrap();
        }
        let now = ["a", "b", "c", "d"].map(at);
        for i in 0..3 {
            assert_eq!(now[i], [start[i][0] + 100.0, start[i][1]]);
        }
        assert_eq!(now[3], start[3]);
        let held: Vec<String> = hub.state().held.iter().map(|(_, id)| id.clone()).collect();
        assert_eq!(held, ["a", "b", "c"]);
        assert!(hub.step(true));
        assert_eq!(["a", "b", "c", "d"].map(at), start);
    }

    #[test]
    fn a_whole_resize_is_one_undo_step_and_the_page_learns_what_has_a_handle() {
        let hub = Hub::open(None).unwrap();
        let open = json!({"op": "open", "surface": "s", "module": "sketch"});
        hub.edit(&[open, json!({"kind": "box", "id": "a", "at": [0, 0], "size": [100, 80]})]).unwrap();
        assert!(hub.watch().0[0].contains(r#""handles":{"a":"size"}"#));
        let size = || hub.stage().current().unwrap().thing("a").unwrap().props["size"].clone();
        let hand = Hand::default();
        for wide in [120.0, 160.0, 200.0] {
            hub.gesture(&hand, "s", "a", Gesture::Resize([wide, 90.0]), wide < 200.0).unwrap();
        }
        assert_eq!(size(), json!([200.0, 90.0]));
        assert!(hub.step(true));
        assert_eq!(size(), json!([100, 80]));
    }
    /// groups (tools): a board with two cards, taken up from another canvas.
    fn carried() -> crate::transfer::Carried {
        let from = crate::stage::tests::stage(json!([
            {"op": "open", "surface": "s", "module": "board", "title": "Sign-up"},
            {"kind": "card", "id": "form", "title": "Form"},
            {"kind": "card", "id": "confirm", "title": "Confirm"},
        ]));
        crate::transfer::carry(&from, "s", None).unwrap()
    }

    #[test]
    fn what_comes_from_another_canvas_is_one_undo_step_is_saved_and_does_nothing_after_another_opening() {
        let folder = std::env::temp_dir().join(format!("gruve-canvas-adopt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let file = folder.join("canvas.json");
        let hub = Hub::open(Some(file.clone())).unwrap();
        hub.edit(&[open("s"), note("s", "a")]).unwrap();
        // This canvas has an `s` of its own, so what comes is called otherwise. It comes into view beside what is there.
        let adopted = hub.adopt(hub.turn(), &carried(), false).unwrap();
        let renamed = vec![("s".to_owned(), "s-2".to_owned())];
        assert_eq!(adopted, Adopted { surface: "s-2".into(), renamed, unsaved: None });
        assert_eq!(hub.stage().shown, ["s", "s-2"]);
        assert_eq!(hub.stage().surface("s-2").unwrap().things.len(), 2);
        assert!(std::fs::read_to_string(&file).unwrap().contains("\"Confirm\""));
        // Its things keep their numbers, and the next one goes on from them.
        let report = hub.edit(&[json!({"surface": "s-2", "kind": "note", "id": "b", "text": "b"})]).unwrap();
        assert_eq!(report, "Done. New: #3 b on `s-2`.");
        // One step back for the note, and one for all that came.
        assert!(hub.step(true) && hub.step(true));
        assert!(hub.stage().surface("s-2").is_none());
        assert_eq!(hub.stage().shown, ["s"]);
        assert_eq!(hub.stage().surface("s").unwrap().things.len(), 1);
        assert!(!std::fs::read_to_string(&file).unwrap().contains("\"Confirm\""));
        // What was said about `s-2` must not come to mean something else.
        assert_eq!(hub.adopt(hub.turn(), &carried(), false).unwrap().surface, "s-3");
        // Words that were said to this canvas bring nothing to the next one.
        let before = hub.turn();
        hub.switch(another("Other")).unwrap();
        assert_eq!(hub.adopt(before, &carried(), false), Err(None));
        assert_eq!(hub.stage().surfaces.len(), 1);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn what_a_move_brought_is_not_taken_away_by_undo_and_what_is_done_after_it_still_is() {
        let hub = Hub::open(None).unwrap();
        hub.edit(&[open("s"), note("s", "a")]).unwrap();
        // The other canvas gives it up right after this, so it is the only one there is.
        let adopted = hub.adopt(hub.turn(), &carried(), true).unwrap();
        assert_eq!(adopted.surface, "s-2");
        assert!(!hub.step(true));
        assert_eq!(hub.stage().surface("s-2").unwrap().things.len(), 2);
        // A person can still take a card away here, and have it back.
        hub.edit(&[json!({"op": "remove", "surface": "s-2", "id": "form"})]).unwrap();
        assert_eq!(hub.stage().surface("s-2").unwrap().things.len(), 1);
        assert!(hub.step(true) && !hub.step(true));
        assert_eq!(hub.stage().surface("s-2").unwrap().things.len(), 2);
    }

    #[test]
    fn what_came_and_could_not_be_saved_is_there_and_says_so() {
        let folder = std::env::temp_dir().join(format!("gruve-canvas-adopt-unsaved-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let hub = Hub::open(Some(folder.join("canvas.json"))).unwrap();
        // A folder in the place of the file makes saving fail, whoever runs the test.
        std::fs::create_dir_all(folder.join("canvas.json")).unwrap();
        let adopted = hub.adopt(hub.turn(), &carried(), false).unwrap();
        assert!(adopted.unsaved.is_some_and(|why| why.starts_with("The canvas could not be saved")));
        assert_eq!(hub.stage().surface("s").unwrap().things.len(), 2);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_move_takes_away_only_what_is_still_as_it_was_taken_up() {
        let hub = Hub::open(None).unwrap();
        hub.edit(&[open("s"), note("s", "a"), note("s", "b")]).unwrap();
        let take = || {
            let stage = hub.stage();
            let carried = crate::transfer::carry(&stage, "s", Some(&["a".to_owned()])).unwrap();
            (stage.surface("s").unwrap().clone(), carried)
        };
        let notes = || hub.stage().current().unwrap().things.iter().map(|t| t.id.clone()).collect::<Vec<_>>();
        // The person changes the note while it is on its way. The other canvas has the old one, so this one stays.
        let (seen, carried) = take();
        hub.edit(&[json!({"op": "set", "id": "a", "text": "Budget"})]).unwrap();
        let refused = hub.part_with(hub.turn(), &seen, &carried, false).unwrap_err().unwrap();
        assert!(refused.contains("was changed while it was being moved"), "{refused}");
        assert_eq!(notes(), ["a", "b"]);
        // Words said to another opening take nothing away.
        let (seen, carried) = take();
        assert_eq!(hub.part_with(hub.turn() + 1, &seen, &carried, false), Err(None));
        assert_eq!(notes(), ["a", "b"]);
        // As it was taken up, it goes, in one step that can be undone.
        hub.part_with(hub.turn(), &seen, &carried, false).unwrap();
        assert_eq!(notes(), ["b"]);
        assert!(hub.step(true));
        assert_eq!(notes(), ["a", "b"]);
    }
}
