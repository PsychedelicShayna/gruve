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

    /// Puts what is being written on top of what there is now.
    fn refresh_draft(&mut self) {
        if let Some((edits, _)) = self.draft.take() {
            self.redraft(edits);
        }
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

    /// The canvas in words for the assistant, which from then on knows what is in view. If it has already `written` more,
    /// that was before it could read this, and nobody can tell which surface it meant if the person turned meanwhile.
    pub fn look(&self, written: bool) -> String {
        let state = &mut *self.state();
        let turned = state.known.as_ref().is_some_and(|known| known.shown != state.stage.shown);
        state.unsure = written && (state.unsure || turned);
        if let Some(known) = &mut state.known {
            known.shown.clone_from(&state.stage.shown);
        }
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
        // A draft can bring something into view. That is the assistant's doing, so it is no turning away.
        let drafted = state.draft.as_ref().map(|(_, draft)| &draft.shown).filter(|shown| **shown != now.shown);
        let known_view = state.known.as_ref().map(|known| &known.shown);
        let meant = if drafted.is_some_and(|shown| shown == view) { known_view.map_or(view, |v| v) } else { view };
        let meant: Vec<String> = meant.iter().filter(|id| now.surface(id).is_some()).cloned().collect();
        let gone = view.first().filter(|id| now.surface(id).is_none() && !meant.contains(id));
        let gone = gone.filter(|_| drafted.is_none_or(|shown| shown != view));
        if gone.is_some() {
            // Then no other surface may take its place.
            now.shown.clear();
        } else if !meant.is_empty() {
            now.shown = meant;
        }
        let elsewhere = state.turned || known_view.is_some_and(|known| *known != now.shown);
        state.unsure = busy && (state.unsure || elsewhere);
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
        if let Some(id) = gone {
            news.push(format!("The person said this about surface `{id}`, which is gone."));
        }
        if state.draft.is_some() && !view.is_empty() {
            // Without this, nobody could tell whether the words are about the draft or about what was there before.
            news.push(format!("In view when the person said this: `{}`.", view.join("`, `")));
        }
        news
    }

    /// For an assistant that has seen nothing yet, or may have missed something.
    pub fn forget_known(&self) {
        let mut state = self.state();
        (state.known, state.unsure) = (None, false);
    }

    /// Applies a batch that the assistant wrote, in place of its draft. It knows what it wrote, so this is no news to it.
    /// `rest` is what it has written beyond this batch, which stays a draft.
    pub fn paint(&self, edits: &[Value], rest: Vec<Value>) -> Result<String, String> {
        let mut state = self.state();
        let result = state.imagine(edits);
        let drafted = state.draft.take().is_some();
        if !rest.is_empty() {
            state.draft = Some((rest, Stage::default()));
        } else if result.is_ok() {
            // The draft that the person turned away from is done. What the assistant shows from now on, it means to show.
            state.turned = false;
        }
        match result {
            Ok((applied, view)) => {
                if let Some(known) = &state.known {
                    let known = news::learn(known, &state.stage, &applied.stage);
                    state.known = Some(Stage { shown: view, ..known });
                }
                Ok(self.apply(&mut state, applied))
            }
            Err(problem) => {
                if drafted {
                    // Take back what was shown too early.
                    state.refresh_draft();
                    let _ = self.viewports.send(state.message());
                }
                Err(problem)
            }
        }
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
        let show = [json!({"op": "show", "surfaces": surfaces})];
        let applied = state.stage.apply(&show);
        if applied.is_err() && state.draft.as_ref().is_some_and(|(_, draft)| draft.apply(&show).is_ok()) {
            // They return to what is only a draft yet, so they follow it again.
            state.turned = false;
            let _ = self.publish(&mut state);
            return Ok(());
        }
        state.stage = applied?.stage;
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
        state.refresh_draft();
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
        assert!(hub.paint(&edits, vec![]).is_err());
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
        hub.paint(&edits, vec![]).unwrap();
        assert!(has(&hub.stage(), "s") && !has(&hub.stage(), "t"));
        assert_eq!(hub.stage().shown, ["s"]);
        // Once it has looked, or has turned to a surface itself, it means that one.
        hub.look(false);
        hub.paint(&[json!({"kind": "note", "id": "b", "text": "b"})], vec![]).unwrap();
        assert!(hub.stage().surface("s").unwrap().thing("b").is_some());
        hub.show(&["t".into()]).unwrap();
        hub.paint(&[json!({"op": "show", "surfaces": ["t"]})], vec![]).unwrap();
        hub.paint(&[json!({"kind": "note", "id": "c", "text": "c"})], vec![]).unwrap();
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
        // They can also come back to it, although it is only a draft.
        hub.show(&["t".into()]).unwrap();
        assert_eq!(hub.view(), ["t"]);
        hub.show(&["s".into()]).unwrap();
        hub.paint(&[open, note("b")], vec![]).unwrap();
        assert_eq!(hub.view(), ["s"]);
        // The assistant goes on where it was.
        hub.paint(&[note("c")], vec![]).unwrap();
        assert_eq!(hub.stage().surface("t").unwrap().things.len(), 2);
    }

    #[test]
    fn a_board_shown_after_that_draft_comes_into_view() {
        let hub = hub();
        news(&hub, false);
        let open = |surface: &str| json!({"op": "open", "surface": surface, "module": "board"});
        hub.draft(Some(vec![open("t")]));
        hub.show(&["s".into()]).unwrap();
        hub.paint(&[open("t")], vec![]).unwrap();
        assert_eq!(hub.view(), ["s"]);
        hub.paint(&[json!({"op": "show", "surfaces": ["t"]})], vec![]).unwrap();
        assert_eq!(hub.view(), ["t"]);
    }

    #[test]
    fn a_look_does_not_redirect_what_was_already_written() {
        let hub = hub();
        hub.edit(&[json!({"op": "open", "surface": "t", "module": "board"})]).unwrap();
        hub.edit(&[json!({"kind": "note", "id": "a", "text": "another"})]).unwrap();
        news(&hub, false);
        hub.show(&["s".into()]).unwrap();
        let before = hub.stage();
        hub.look(true);
        let remove = [json!({"op": "remove", "id": "#1"})];
        assert!(hub.paint(&remove, vec![]).unwrap_err().contains("name the `surface`"));
        assert_eq!(hub.stage(), before);
        // After another look it has read what is in view.
        hub.look(false);
        hub.paint(&remove, vec![]).unwrap();
        assert!(hub.stage().surface("s").unwrap().things.is_empty());
    }

    #[test]
    fn words_about_a_surface_that_is_gone_mean_no_other() {
        let hub = hub();
        let view = hub.view();
        hub.edit(&[json!({"op": "open", "surface": "t", "module": "board"}), json!({"kind": "note", "text": "b"})])
            .unwrap();
        hub.edit(&[json!({"op": "close", "surface": "s"})]).unwrap();
        let news = hub.news(&view, false);
        assert!(news.last().unwrap().contains("about surface `s`, which is gone"), "{news:?}");
        assert!(hub.paint(&[json!({"op": "remove", "id": "#1"})], vec![]).is_err());
        hub.paint(&[json!({"op": "remove", "surface": "t", "id": "#1"})], vec![]).unwrap();
        assert_eq!(hub.view(), ["t"]);
    }

    #[test]
    fn words_during_a_draft_say_whether_they_are_about_it() {
        let note = |id: &str| json!({"kind": "note", "id": id, "text": id});
        let open = json!({"op": "open", "surface": "t", "module": "board"});
        for turns_away in [true, false] {
            let hub = hub();
            news(&hub, false);
            let edits = [note("b"), open.clone(), note("c")];
            hub.draft(Some(edits[..2].to_vec()));
            if turns_away {
                hub.show(&["s".into()]).unwrap();
            }
            let view = if turns_away { "s" } else { "t" };
            assert_eq!(news(&hub, true), [format!("In view when the person said this: `{view}`.")]);
            hub.draft(Some(edits.to_vec()));
            assert_eq!(hub.view(), [view]);
            if turns_away {
                // It began to write for one surface and was then told about the other.
                assert!(hub.paint(&edits, vec![]).unwrap_err().contains("name the `surface`"));
                let mut named = edits.to_vec();
                named[0]["surface"] = json!("s");
                hub.paint(&named, vec![]).unwrap();
                assert!(hub.paint(&[json!({"op": "remove", "id": "#1"})], vec![]).is_err());
            } else {
                hub.paint(&edits, vec![]).unwrap();
            }
            assert_eq!(hub.view(), [view]);
            let things = |surface: &str| hub.stage().surface(surface).unwrap().things.len();
            assert_eq!((things("s"), things("t")), (2, 1));
        }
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
        let error = hub.paint(&[json!({"op": "remove", "id": "a"})], vec![]).unwrap_err();
        assert!(error.contains("name the `surface`"), "{error}");
        assert_eq!(hub.stage(), before);
        hub.paint(&[json!({"op": "remove", "surface": "t", "id": "a"})], vec![]).unwrap();
        assert_eq!(hub.stage().shown, ["s"]);
        // Opening what is in view already does not say which of several comes first.
        hub.show(&["s".into(), "t".into()]).unwrap();
        news(&hub, true);
        let open = json!({"op": "open", "surface": "t", "title": "T"});
        assert!(hub.paint(&[open.clone(), json!({"op": "remove", "id": "a"})], vec![]).is_err());
        hub.paint(&[open], vec![]).unwrap();
        assert!(hub.paint(&[json!({"op": "remove", "id": "a"})], vec![]).is_err());
        // With the next words everyone agrees again.
        news(&hub, false);
        hub.paint(&[json!({"op": "remove", "id": "a"})], vec![]).unwrap();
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
