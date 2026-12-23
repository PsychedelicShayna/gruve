//! The one live canvas: applies edits, remembers history, saves, and tells every open viewport.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{Context, anyhow};
use serde_json::{Value, json};
use tokio::sync::broadcast;

use crate::modules::Gesture;
use crate::news;
use crate::stage::Stage;

/// Undo steps kept. A step is a small document, so this is about memory only in extreme cases.
const HISTORY: usize = 200;

pub struct Hub {
    state: Mutex<State>,
    viewports: broadcast::Sender<Arc<str>>,
    file: Option<PathBuf>,
}

#[derive(Default)]
struct State {
    stage: Stage,
    past: Vec<Stage>,
    future: Vec<Stage>,
    /// A drag is under way: its steps so far are one change.
    dragging: bool,
    /// Edits the assistant is still writing, and the stage with those that already work. Never saved.
    draft: Option<(Vec<Value>, Stage)>,
    /// The stage as the assistant knows it, or `None` if it knows nothing yet.
    known: Option<Stage>,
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
            "live": self.dragging,
            "shown": shown.collect::<Vec<_>>(),
            "surfaces": all.collect::<Vec<_>>(),
        })
        .to_string()
        .into()
    }

    /// Shows as many of the edits as already work, on top of the current stage.
    fn redraft(&mut self, edits: Vec<Value>) {
        // The last edit may name something that is yet to come, and then the picture before it is the best there is.
        let stage = self.stage.apply(&edits).map(|a| a.stage).ok();
        let stage = stage.or_else(|| self.draft.take().map(|(_, stage)| stage));
        self.draft = stage.map(|stage| (edits, stage));
    }
}

fn mood_message(mood: &str) -> Arc<str> {
    json!({"type": "mood", "mood": mood}).to_string().into()
}

impl Hub {
    /// Opens the canvas saved in `file`, or an empty one. Without a file nothing is saved.
    pub fn open(file: Option<PathBuf>) -> anyhow::Result<Self> {
        let stage = match &file {
            Some(path) if path.exists() => {
                let text = std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
                // Starting empty would overwrite the file with the next change, so a damaged one stops here instead.
                Stage::load(&text)
                    .map_err(|e| anyhow!("{} is not a canvas this version can open: {e}", path.display()))?
            }
            _ => Stage::default(),
        };
        Ok(Self {
            state: Mutex::new(State { stage, mood: "away", ..State::default() }),
            viewports: broadcast::channel(64).0,
            file,
        })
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

    /// Shows edits that the assistant is still writing, or stops showing them.
    pub fn draft(&self, edits: Option<&[Value]>) {
        let mut state = self.state();
        match edits {
            Some(edits) => state.redraft(edits.to_vec()),
            None if state.draft.take().is_none() => return,
            None => {}
        }
        let _ = self.viewports.send(state.message());
    }

    /// Everything the assistant should hear about since it last did. After that it counts as known.
    pub fn news(&self) -> Vec<String> {
        let state = &mut *self.state();
        let known = state.known.replace(state.stage.clone());
        news::since(known.as_ref(), &state.stage)
    }

    /// For a new assistant, which has seen nothing yet.
    pub fn forget_known(&self) {
        self.state().known = None;
    }

    /// Applies a batch that the assistant wrote, in place of its draft. It knows what it wrote, so this is no news to it.
    pub fn paint(&self, edits: &[Value]) -> Result<String, String> {
        let mut state = self.state();
        let drafted = state.draft.take().is_some();
        let before = state.stage.clone();
        let result = self.apply(&mut state, edits);
        if result.is_err() && drafted {
            // Take back what was shown too early.
            let _ = self.viewports.send(state.message());
        }
        if let Some(known) = &state.known {
            state.known = Some(news::learn(known, &before, &state.stage));
        }
        result
    }

    /// Applies a batch from anyone else.
    pub fn edit(&self, edits: &[Value]) -> Result<String, String> {
        self.apply(&mut self.state(), edits)
    }

    /// Applies a batch and reports, in words, what the assistant needs to know about it.
    fn apply(&self, state: &mut State, edits: &[Value]) -> Result<String, String> {
        let applied = state.stage.apply(edits)?;
        state.dragging = false;
        state.advance(applied.stage);
        self.publish(state);
        let added: Vec<_> = applied.added.iter().map(|(_, n, id)| format!("#{n} {id}")).collect();
        Ok(if added.is_empty() { "Done.".into() } else { format!("Done. New: {}.", added.join(", ")) })
    }

    /// Applies what a person did with a pointer. While `live`, later steps replace earlier ones in the same undo step.
    pub fn gesture(&self, surface: &str, id: &str, gesture: Gesture, live: bool) -> Result<(), String> {
        let mut state = self.state();
        let target = state.stage.surface(surface).ok_or("that surface is gone")?;
        let mut edits = target.module().gesture(target, id, gesture);
        for edit in &mut edits {
            edit["surface"] = json!(surface);
        }
        let next = state.stage.apply(&edits)?.stage;
        if state.dragging {
            state.stage = next;
        } else {
            state.advance(next);
        }
        state.dragging = live;
        if let Some((edits, _)) = state.draft.take() {
            state.redraft(edits);
        }
        self.publish(&state);
        Ok(())
    }

    /// Steps back, or forward again. Returns whether there was anywhere to go.
    pub fn step(&self, back: bool) -> bool {
        let mut state = self.state();
        let state = &mut *state;
        let (from, to) = if back { (&mut state.past, &mut state.future) } else { (&mut state.future, &mut state.past) };
        let Some(stage) = from.pop() else { return false };
        to.push(std::mem::replace(&mut state.stage, stage));
        state.dragging = false;
        self.publish(state);
        true
    }

    fn publish(&self, state: &State) {
        // Nobody watching is fine.
        let _ = self.viewports.send(state.message());
        if state.dragging {
            return;
        }
        if let Some(path) = &self.file
            && let Err(error) = save(path, &state.stage)
        {
            eprintln!("The canvas could not be saved: {error:#}");
        }
    }
}

/// Writes beside the file and renames, so that a crash leaves the old or the new canvas and never half of one.
fn save(path: &Path, stage: &Stage) -> anyhow::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let partial = path.with_extension("json.partial");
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
    fn undo_stops_at_the_beginning() {
        let hub = hub();
        assert!(hub.step(true));
        assert!(!hub.step(true));
        assert!(hub.stage().surfaces.is_empty());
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
        hub.draft(Some(&edits[..1]));
        assert!(later.try_recv().unwrap().contains("\"thing\":\"b\""));
        // An edit that cannot work yet leaves the last good picture.
        hub.draft(Some(&edits));
        assert!(later.try_recv().unwrap().contains("\"thing\":\"b\""));
        assert!(hub.stage().current().unwrap().thing("b").is_none());
        assert!(hub.paint(&edits).is_err());
        assert!(!later.try_recv().unwrap().contains("\"thing\":\"b\""));
        assert!(hub.step(true) && !hub.step(true));
    }

    #[test]
    fn a_saved_canvas_comes_back_and_a_damaged_one_is_left_alone() {
        let path = std::env::temp_dir().join(format!("gruve-canvas-test-{}", std::process::id())).join("canvas.json");
        let hub = Hub::open(Some(path.clone())).unwrap();
        hub.edit(&[json!({"op": "open", "surface": "s", "module": "board", "title": "Kept"})]).unwrap();
        assert_eq!(Hub::open(Some(path.clone())).unwrap().stage(), hub.stage());
        std::fs::write(&path, "{").unwrap();
        assert!(Hub::open(Some(path.clone())).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
