//! The one live canvas: applies edits, remembers history, saves, and tells every open viewport.

use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{Context, anyhow};
use serde_json::{Value, json};
use tokio::sync::broadcast;

use crate::modules::Gesture;
use crate::news;
use crate::stage::{Applied, Stage};

/// Undo steps kept. A step is a small document, so this is about memory only in extreme cases.
const HISTORY: usize = 200;

pub struct Hub {
    state: Mutex<State>,
    viewports: broadcast::Sender<Arc<str>>,
    file: Option<PathBuf>,
    /// Held for as long as the canvas is open.
    _lock: Option<File>,
}

#[derive(Default)]
struct State {
    stage: Stage,
    past: Vec<Stage>,
    future: Vec<Stage>,
    /// The surface and thing of a drag under way: its steps so far are one change.
    dragging: Option<(String, String)>,
    /// Edits the assistant is still writing, and the stage with those that already work. Never saved.
    draft: Option<(Vec<Value>, Stage)>,
    /// The stage as the assistant knows it, or `None` if it knows nothing yet.
    known: Option<Stage>,
    /// The person turned to another surface and spoke while the assistant was busy. Until it is done, nobody can tell
    /// which of the two it means when it names none.
    unsure: bool,
    /// The person turned to another surface while a draft was shown, and stays there until the answer is over.
    turned: bool,
    /// Surfaces of which the assistant only heard the name, because they were out of view when it was told everything.
    untold: Vec<String>,
    /// What the assistant is doing.
    mood: &'static str,
}

impl State {
    fn advance(&mut self, next: Stage) {
        self.past.push(std::mem::replace(&mut self.stage, next));
        if self.past.len() > HISTORY {
            self.past.remove(0);
        }
        self.future.clear();
    }

    /// What a viewport needs to draw everything.
    fn message(&self) -> Arc<str> {
        let stage = self.draft.as_ref().map_or(&self.stage, |(_, stage)| stage);
        let shown = stage
            .in_view()
            .map(|s| json!({"id": s.id, "module": s.module, "title": s.title, "scene": s.module().paint(s)}));
        let all = stage.surfaces.iter().map(|s| json!({"id": s.id, "title": s.title, "module": s.module}));
        json!({
            "type": "stage",
            // The pointer is in charge during a drag, so the painter follows it instead of gliding after it.
            "live": self.dragging.is_some(),
            "shown": shown.collect::<Vec<_>>(),
            "surfaces": all.collect::<Vec<_>>(),
        })
        .to_string()
        .into()
    }

    /// Shows as many of the edits as already work, on top of the current stage.
    fn redraft(&mut self, edits: Vec<Value>) {
        // The last edit may name something that is yet to come, and then the picture before it is the best there is.
        let stage = (0..=edits.len()).rev().find_map(|n| self.imagine(&edits[..n]).ok()).map(|(a, _)| a.stage);
        self.draft = stage.map(|stage| (edits, stage));
    }

    /// The assistant's edits on the current stage. One that names no surface means the first in the view the assistant
    /// knows, even if the person has looked elsewhere since. Their view then only changes if the edits say so. Also returns
    /// what the assistant takes to be in view afterwards.
    fn imagine(&self, edits: &[Value]) -> Result<(Applied, Vec<String>), String> {
        let before_turning = edits.iter().take_while(|edit| !self.decides(edit));
        if self.unsure
            && let Some(i) = before_turning.map(|edit| &edit["surface"]).position(Value::is_null)
        {
            return Err(format!(
                "Edit {} is wrong: the person has turned to another surface, so name the `surface` in every edit. \
                 Nothing was changed.",
                i + 1
            ));
        }
        let mut seen = self.stage.clone();
        if let Some(known) = &self.known {
            seen.shown.clone_from(&known.shown);
            if seen.current().is_none() {
                seen.shown.clear();
            }
            seen.shown.retain(|id| self.stage.surface(id).is_some());
        }
        let mut applied = seen.apply(edits)?;
        let view = applied.stage.shown.clone();
        if self.turned || !turns(edits) {
            let mut shown = self.stage.shown.clone();
            shown.retain(|id| applied.stage.surface(id).is_some());
            if !shown.is_empty() {
                applied.stage.shown = shown;
            }
        }
        Ok((applied, view))
    }

    /// Whether it is clear after this edit which surface is the first in view. Opening one that exists may leave the order
    /// as it is.
    fn decides(&self, edit: &Value) -> bool {
        match edit["op"].as_str() {
            Some("show") => true,
            Some("open") => edit["surface"].as_str().is_some_and(|id| self.stage.surface(id).is_none()),
            _ => false,
        }
    }
}

/// Whether these edits bring something into view.
fn turns(edits: &[Value]) -> bool {
    edits.iter().any(|edit| matches!(edit["op"].as_str(), Some("open" | "show")))
}

fn mood_message(mood: &str) -> Arc<str> {
    json!({"type": "mood", "mood": mood}).to_string().into()
}

impl Hub {
    /// Opens the canvas saved in `file`, or an empty one. Without a file nothing is saved.
    pub fn open(file: Option<PathBuf>) -> anyhow::Result<Self> {
        let lock = file.as_deref().map(lock).transpose()?;
        let stage = match &file {
            Some(path) if path.exists() => {
                let text = std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
                // Starting empty would overwrite the file with the next change, so a damaged one stops here instead.
                Stage::load(&text)
                    .map_err(|e| anyhow!("{} is not a canvas this version can open: {e}", path.display()))?
            }
            _ => Stage::default(),
        };
        let state = Mutex::new(State { stage, mood: "away", ..State::default() });
        Ok(Self { state, viewports: broadcast::channel(64).0, file, _lock: lock })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The picture and the assistant's mood as they are now, and everything that follows.
    pub fn watch(&self) -> (Vec<Arc<str>>, broadcast::Receiver<Arc<str>>) {
        let state = self.state();
        (vec![state.message(), mood_message(state.mood)], self.viewports.subscribe())
    }

    /// Sends something that is not part of the canvas to every viewport.
    pub fn tell(&self, message: Value) {
        let _ = self.viewports.send(message.to_string().into());
    }

    pub fn set_mood(&self, mood: &'static str) {
        self.state().mood = mood;
        let _ = self.viewports.send(mood_message(mood));
    }

    pub fn stage(&self) -> Stage {
        self.state().stage.clone()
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

    /// The canvas in words for the assistant, which from then on knows what is in view.
    pub fn look(&self) -> String {
        let state = &mut *self.state();
        if let Some(known) = &mut state.known {
            known.shown.clone_from(&state.stage.shown);
        }
        state.unsure = false;
        state.untold.retain(|id| !state.stage.shown.contains(id));
        state.stage.describe()
    }

    /// Shows edits that the assistant is still writing, or stops showing them.
    pub fn draft(&self, edits: Option<Vec<Value>>) {
        let mut state = self.state();
        state.turned &= edits.is_some();
        match edits {
            Some(edits) => state.redraft(edits),
            None if state.draft.take().is_none() => return,
            None => {}
        }
        let _ = self.viewports.send(state.message());
    }

    /// Everything the assistant should hear about since it last did. After that it counts as known. A `busy` assistant
    /// hears it at some later moment, and until then goes by what it knew before. `view` is what the person had in view when
    /// they spoke, which is what their words are about.
    pub fn news(&self, view: &[String], busy: bool) -> Vec<String> {
        let state = &mut *self.state();
        let mut now = state.stage.clone();
        let view: Vec<String> = view.iter().filter(|id| now.surface(id).is_some()).cloned().collect();
        if !view.is_empty() {
            now.shown = view;
        }
        let elsewhere = state.known.as_ref().is_some_and(|known| known.shown != now.shown);
        state.unsure = busy && (state.unsure || elsewhere);
        state.turned = false;
        let known = state.known.replace(now.clone());
        let mut news = news::since(known.as_ref(), &now);
        let hidden = |id: &String| !now.shown.contains(id);
        if known.is_none() {
            state.untold = now.surfaces.iter().map(|s| s.id.clone()).filter(hidden).collect();
        } else {
            let seen = now.in_view().filter(|s| state.untold.contains(&s.id));
            news.extend(seen.map(|s| format!("As it is now: {}", s.describe())));
            state.untold.retain(hidden);
        }
        news
    }

    /// For an assistant that has seen nothing yet, or may have missed something.
    pub fn forget_known(&self) {
        let mut state = self.state();
        (state.known, state.unsure) = (None, false);
    }

    /// Applies a batch that the assistant wrote, in place of its draft. It knows what it wrote, so this is no news to it.
    pub fn paint(&self, edits: &[Value]) -> Result<String, String> {
        let mut state = self.state();
        let drafted = state.draft.take().is_some();
        let before = state.stage.clone();
        let decided = edits.iter().any(|edit| state.decides(edit));
        let result = state.imagine(edits).map(|(applied, view)| (self.apply(&mut state, applied), view));
        if result.is_err() && drafted {
            // Take back what was shown too early.
            let _ = self.viewports.send(state.message());
        }
        if let Some(known) = &state.known {
            let mut known = news::learn(known, &before, &state.stage);
            if let Ok((_, view)) = &result {
                known.shown.clone_from(view);
                state.unsure &= !decided;
            }
            state.known = Some(known);
        }
        result.map(|(report, _)| report)
    }

    /// Applies a batch from anyone else.
    pub fn edit(&self, edits: &[Value]) -> Result<String, String> {
        let mut state = self.state();
        let applied = state.stage.apply(edits)?;
        Ok(self.apply(&mut state, applied))
    }

    /// Takes over an applied batch and reports, in words, what the assistant needs to know about it.
    fn apply(&self, state: &mut State, applied: Applied) -> String {
        state.dragging = None;
        // An edit that changes nothing is not a step, and must not take away what can be redone.
        if applied.stage != state.stage {
            state.advance(applied.stage);
        }
        let saved = self.publish(state);
        // With several surfaces in view it is not obvious where something went.
        let several = state.stage.shown.len() > 1;
        let name = |(surface, n, id): &(String, u32, String)| {
            if several { format!("#{n} {id} on `{surface}`") } else { format!("#{n} {id}") }
        };
        let added: Vec<_> = applied.added.iter().map(name).collect();
        let done = if added.is_empty() { "Done.".into() } else { format!("Done. New: {}.", added.join(", ")) };
        saved.map_or_else(|problem| format!("{done} {problem}"), |()| done.clone())
    }

    /// Puts surfaces in view. Looking around is not a change, so it leaves undo and redo alone.
    pub fn show(&self, surfaces: &[String]) -> Result<(), String> {
        let mut state = self.state();
        state.stage = state.stage.apply(&[json!({"op": "show", "surfaces": surfaces})])?.stage;
        state.turned |= state.draft.is_some();
        let _ = self.publish(&mut state);
        Ok(())
    }

    /// Applies what a person did with a pointer. While `live`, later steps replace earlier ones in the same undo step.
    pub fn gesture(&self, surface: &str, id: &str, gesture: Gesture, live: bool) -> Result<(), String> {
        let mut state = self.state();
        let target = state.stage.surface(surface).ok_or("that surface is gone")?;
        let mut edits = target.module().gesture(target, id, gesture);
        if edits.is_empty() {
            drop(state);
            // The end of a drag still has to be saved, even if the last place means nothing.
            if !live {
                self.let_go(surface, id);
            }
            return Ok(());
        }
        for edit in &mut edits {
            edit["surface"] = json!(surface);
        }
        let next = state.stage.apply(&edits)?.stage;
        let target = Some((surface.to_owned(), id.to_owned()));
        if state.dragging == target {
            state.stage = next;
        } else {
            state.advance(next);
        }
        state.dragging = target.filter(|_| live);
        // The viewports are told about a problem with saving, so the gesture itself has worked.
        let _ = self.publish(&mut state);
        Ok(())
    }

    /// Ends a drag whose viewport went away before the pointer was released.
    pub fn let_go(&self, surface: &str, id: &str) {
        let mut state = self.state();
        if state.dragging.as_ref().is_some_and(|(s, i)| s == surface && i == id) {
            state.dragging = None;
            let _ = self.publish(&mut state);
        }
    }

    /// Steps back, or forward again. Returns whether there was anywhere to go.
    pub fn step(&self, back: bool) -> bool {
        let mut state = self.state();
        let state = &mut *state;
        let (from, to) = if back { (&mut state.past, &mut state.future) } else { (&mut state.future, &mut state.past) };
        let Some(mut stage) = from.pop() else { return false };
        stage.keep_numbers(&state.stage);
        to.push(std::mem::replace(&mut state.stage, stage));
        state.dragging = None;
        let _ = self.publish(state);
        true
    }

    /// Tells the viewports and saves. The change stands even if it cannot be saved, but then everyone hears about it.
    fn publish(&self, state: &mut State) -> Result<(), String> {
        // What is being written goes on top of what there is now.
        if let Some((edits, _)) = state.draft.take() {
            state.redraft(edits);
        }
        // Nobody watching is fine.
        let _ = self.viewports.send(state.message());
        if state.dragging.is_some() {
            return Ok(());
        }
        let Some(path) = &self.file else { return Ok(()) };
        save(path, &state.stage).map_err(|error| {
            let problem = format!("The canvas could not be saved: {error:#}");
            eprintln!("{problem}");
            let _ = self.viewports.send(json!({"type": "problem", "text": problem}).to_string().into());
            problem
        })
    }
}

/// The path with something added to its full name, so that `a.v1` and `a.v2` stay apart.
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// Keeps a second canvas away from the same file, because each would overwrite what the other saved.
fn lock(path: &Path) -> anyhow::Result<File> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    // A file of its own, because saving replaces the canvas file.
    let beside = with_suffix(path, ".lock");
    // Its content is left alone, in case someone has a file of that name.
    let file = File::options().create(true).truncate(false).write(true).open(&beside);
    let file = file.with_context(|| format!("cannot write {}", beside.display()))?;
    file.try_lock().map_err(|error| match error {
        TryLockError::WouldBlock => {
            anyhow!("{} is open in another canvas; use --file for a different one, or --no-file", path.display())
        }
        TryLockError::Error(error) => anyhow!("cannot lock {}: {error}", beside.display()),
    })?;
    Ok(file)
}

/// Writes beside the file and renames, so that a crash leaves the old or the new canvas and never half of one.
fn save(path: &Path, stage: &Stage) -> anyhow::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let partial = with_suffix(path, ".partial");
    std::fs::write(&partial, serde_json::to_string(stage)?)?;
    std::fs::rename(&partial, path).with_context(|| format!("writing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hub() -> Hub {
        let hub = Hub::open(None).unwrap();
        hub.edit(&[
            json!({"op": "open", "surface": "s", "module": "board"}),
            json!({"kind": "note", "id": "a", "text": "a"}),
        ])
        .unwrap();
        hub
    }

    fn news(hub: &Hub, busy: bool) -> Vec<String> {
        hub.news(&hub.view(), busy)
    }

    fn position(hub: &Hub) -> [f32; 2] {
        hub.stage().current().unwrap().thing("a").unwrap().pos.unwrap()
    }

    #[test]
    fn a_whole_drag_is_one_undo_step() {
        let hub = hub();
        let start = position(&hub);
        for x in 1..=5 {
            hub.gesture("s", "a", Gesture::Move([x as f32 * 10.0, 0.0]), true).unwrap();
        }
        hub.gesture("s", "a", Gesture::Move([60.0, 0.0]), false).unwrap();
        assert_eq!(position(&hub), [60.0, 0.0]);
        assert!(hub.step(true));
        assert_eq!(position(&hub), start);
        assert!(hub.step(false));
        assert_eq!(position(&hub), [60.0, 0.0]);
    }

    #[test]
    fn a_drag_that_never_ended_stays_apart_from_the_next_one() {
        let hub = hub();
        hub.edit(&[json!({"kind": "note", "id": "b", "text": "b"})]).unwrap();
        hub.gesture("s", "a", Gesture::Move([500.0, 0.0]), true).unwrap();
        hub.gesture("s", "b", Gesture::Move([900.0, 0.0]), true).unwrap();
        hub.let_go("s", "a");
        assert!(hub.watch().0[0].contains("\"live\":true"), "the drag of b goes on");
        hub.let_go("s", "b");
        assert!(hub.watch().0[0].contains("\"live\":false"));
        hub.step(true);
        assert_eq!(position(&hub), [500.0, 0.0]);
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
        hub.draft(Some(edits[..1].to_vec()));
        assert!(later.try_recv().unwrap().contains("\"thing\":\"b\""));
        // An edit that cannot work yet leaves the last good picture.
        hub.draft(Some(edits.to_vec()));
        assert!(later.try_recv().unwrap().contains("\"thing\":\"b\""));
        assert!(hub.stage().current().unwrap().thing("b").is_none());
        assert!(hub.paint(&edits).is_err());
        assert!(!later.try_recv().unwrap().contains("\"thing\":\"b\""));
        assert!(hub.step(true) && !hub.step(true));
    }

    #[test]
    fn a_draft_follows_what_the_person_changes_meanwhile() {
        let hub = hub();
        hub.edit(&[json!({"kind": "note", "id": "b", "text": "b"})]).unwrap();
        hub.draft(Some(vec![json!({"kind": "note", "id": "c", "text": "c"})]));
        assert!(hub.step(true));
        let picture = hub.picture();
        let has = |id| picture.current().unwrap().thing(id).is_some();
        assert!(has("a") && !has("b") && has("c"));
    }

    #[test]
    fn looking_elsewhere_does_not_redirect_what_the_assistant_paints() {
        let hub = hub();
        hub.edit(&[json!({"op": "open", "surface": "t", "module": "board"})]).unwrap();
        hub.edit(&[json!({"kind": "note", "id": "a", "text": "another"})]).unwrap();
        news(&hub, false);
        hub.show(&["s".into()]).unwrap();
        let has = |stage: &Stage, surface: &str| stage.surface(surface).unwrap().thing("a").is_some();
        let edits = [json!({"op": "remove", "id": "a"})];
        hub.draft(Some(edits.to_vec()));
        assert!(has(&hub.picture(), "s") && !has(&hub.picture(), "t"));
        hub.paint(&edits).unwrap();
        assert!(has(&hub.stage(), "s") && !has(&hub.stage(), "t"));
        assert_eq!(hub.stage().shown, ["s"]);
        // Once it has looked, or has turned to a surface itself, it means that one.
        hub.look();
        hub.paint(&[json!({"kind": "note", "id": "b", "text": "b"})]).unwrap();
        assert!(hub.stage().surface("s").unwrap().thing("b").is_some());
        hub.show(&["t".into()]).unwrap();
        hub.paint(&[json!({"op": "show", "surfaces": ["t"]})]).unwrap();
        hub.paint(&[json!({"kind": "note", "id": "c", "text": "c"})]).unwrap();
        assert!(hub.stage().surface("t").unwrap().thing("c").is_some());
    }

    #[test]
    fn a_person_who_turns_away_from_a_draft_stays_there() {
        let hub = hub();
        news(&hub, false);
        let open = json!({"op": "open", "surface": "t", "module": "board"});
        let note = |id: &str| json!({"kind": "note", "id": id, "text": id});
        hub.draft(Some(vec![open.clone()]));
        assert_eq!(hub.view(), ["t"]);
        hub.show(&["s".into()]).unwrap();
        assert_eq!(hub.view(), ["s"]);
        hub.draft(Some(vec![open.clone(), note("b")]));
        assert_eq!(hub.view(), ["s"]);
        hub.paint(&[open, note("b")]).unwrap();
        assert_eq!(hub.view(), ["s"]);
        // The assistant goes on where it was.
        hub.paint(&[note("c")]).unwrap();
        assert_eq!(hub.stage().surface("t").unwrap().things.len(), 2);
    }

    #[test]
    fn a_hidden_surface_is_told_when_it_comes_into_view() {
        let hub = hub();
        hub.edit(&[json!({"op": "open", "surface": "t", "module": "board"})]).unwrap();
        assert!(!news(&hub, false).concat().contains("note text:\"a\""));
        assert!(news(&hub, false).is_empty());
        hub.show(&["s".into()]).unwrap();
        assert!(news(&hub, false).concat().contains("note text:\"a\""));
        assert!(news(&hub, false).is_empty());
    }

    #[test]
    fn a_busy_assistant_has_to_name_the_surface_after_the_person_turned_and_spoke() {
        let hub = hub();
        hub.edit(&[json!({"op": "open", "surface": "t", "module": "board"})]).unwrap();
        hub.edit(&[json!({"kind": "note", "id": "a", "text": "another"})]).unwrap();
        news(&hub, false);
        hub.show(&["s".into()]).unwrap();
        news(&hub, true);
        let before = hub.stage();
        let error = hub.paint(&[json!({"op": "remove", "id": "a"})]).unwrap_err();
        assert!(error.contains("name the `surface`"), "{error}");
        assert_eq!(hub.stage(), before);
        hub.paint(&[json!({"op": "remove", "surface": "t", "id": "a"})]).unwrap();
        assert_eq!(hub.stage().shown, ["s"]);
        // Opening what is in view already does not say which of several comes first.
        hub.show(&["s".into(), "t".into()]).unwrap();
        news(&hub, true);
        let open = json!({"op": "open", "surface": "t", "title": "T"});
        assert!(hub.paint(&[open.clone(), json!({"op": "remove", "id": "a"})]).is_err());
        hub.paint(&[open]).unwrap();
        assert!(hub.paint(&[json!({"op": "remove", "id": "a"})]).is_err());
        // With the next words everyone agrees again.
        news(&hub, false);
        hub.paint(&[json!({"op": "remove", "id": "a"})]).unwrap();
        assert!(hub.stage().surfaces.iter().all(|s| s.things.is_empty()));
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
    fn a_saved_canvas_comes_back_and_a_damaged_one_is_left_alone() {
        let path = std::env::temp_dir().join(format!("gruve-canvas-test-{}", std::process::id())).join("canvas.json");
        let hub = Hub::open(Some(path.clone())).unwrap();
        hub.edit(&[json!({"op": "open", "surface": "s", "module": "board", "title": "Kept"})]).unwrap();
        assert!(Hub::open(Some(path.clone())).is_err(), "only one canvas at a time");
        let stage = hub.stage();
        drop(hub);
        assert_eq!(Hub::open(Some(path.clone())).unwrap().stage(), stage);
        std::fs::write(&path, "{").unwrap();
        assert!(Hub::open(Some(path.clone())).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
