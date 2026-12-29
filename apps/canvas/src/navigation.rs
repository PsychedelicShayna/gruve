//! Finding the way back. A place is a document together with the surfaces it showed. The trail remembers the places a
//! person was at, so that "back" returns to the last one and "forward" undoes that, as in a browser. It is kept in
//! memory only: every document saves its own view, and a saved trail would point at surfaces that are gone.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};

use crate::hub::Hub;
use crate::library::{self, Problem};
use crate::server::App;
use crate::stage::Stage;

/// Places kept each way. The oldest is dropped.
const KEPT: usize = 30;
/// A place that was in view for less than this was only passed through, on the way to another.
const PASSING: Duration = Duration::from_millis(800);
pub const NOWHERE: &str = "There is nothing further that way.";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Place {
    pub doc: String,
    pub shown: Vec<String>,
    /// What a person would call it, as it was when they left.
    pub title: String,
}

impl Place {
    fn of(doc: &str, stage: &Stage) -> Self {
        let shown = stage.in_view().find(|surface| !surface.title.is_empty());
        let title = shown.map_or_else(|| library::title(stage), |surface| &surface.title).to_owned();
        Self { doc: doc.to_owned(), shown: stage.shown.clone(), title }
    }

    fn is(&self, doc: &str, stage: &Stage) -> bool {
        self.doc == doc && self.shown == stage.shown
    }

    /// Whether one can still go there from what is open. Surfaces that were closed since are left out of it, and
    /// a place in another document counts until opening it fails.
    fn reachable(&self, doc: &str, stage: &Stage) -> bool {
        if self.doc != doc {
            return true;
        }
        let left = self.left(stage);
        !left.is_empty() && left != stage.shown
    }

    /// The same while the pages show `picture`. A place in the open document whose surfaces the assistant is closing
    /// in what it writes is none to go to: showing it would only take it out of view again.
    fn open_in(&self, doc: &str, stage: &Stage, picture: &Stage) -> bool {
        self.reachable(doc, stage) && (self.doc != doc || !self.left(picture).is_empty())
    }

    /// Its surfaces that are still there.
    fn left(&self, stage: &Stage) -> Vec<String> {
        self.shown.iter().filter(|id| stage.surface(id).is_some()).cloned().collect()
    }
}

/// Where a person asks to go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Go {
    Back,
    Forward,
    /// The surface with this number among those of the open document, in the order they were opened.
    Surface(usize),
}

#[derive(Default)]
pub struct Trail {
    back: Vec<Place>,
    forward: Vec<Place>,
    now: Option<(Place, Instant)>,
    /// A step along the trail is under way, so what comes into view is where it leads and no new place to remember.
    stepping: bool,
}

impl Trail {
    /// Hears of every picture of what is kept, never of a draft. Whatever changed the view, the place that was left
    /// can be gone back to.
    pub fn saw(&mut self, doc: &str, stage: &Stage, at: Instant) {
        if self.now.as_ref().is_some_and(|(now, _)| now.is(doc, stage)) {
            return;
        }
        let left = self.now.replace((Place::of(doc, stage), at));
        if self.stepping {
            return;
        }
        // Nothing in view is nowhere to go back to.
        let stayed = left.filter(|(place, since)| at.duration_since(*since) >= PASSING && !place.shown.is_empty());
        if let Some((place, _)) = stayed {
            put(&mut self.back, place);
        }
        self.forward.clear();
    }

    /// Begins a step: takes the nearest place that way that can still be gone to, and puts where the person is on the
    /// other side. Then the caller goes there and says `arrived` or `missed`. `picture` is what the pages show.
    pub fn step(&mut self, back: bool, doc: &str, stage: &Stage, picture: &Stage) -> Option<Place> {
        let (from, to) = if back { (&mut self.back, &mut self.forward) } else { (&mut self.forward, &mut self.back) };
        let place = loop {
            let place = from.pop()?;
            if place.open_in(doc, stage, picture) {
                break place;
            }
        };
        put(to, Place::of(doc, stage));
        self.stepping = true;
        Some(place)
    }

    /// As if the person had been where they are for a while.
    #[cfg(test)]
    pub fn stay(&mut self) {
        if let Some((_, since)) = &mut self.now {
            *since -= PASSING;
        }
    }

    pub fn arrived(&mut self) {
        self.stepping = false;
    }

    /// The place could not be gone to. It is forgotten, and the person is still where they were.
    pub fn missed(&mut self, back: bool) {
        self.stepping = false;
        let put = if back { &mut self.forward } else { &mut self.back };
        put.pop();
    }

    /// The place is still there, but it cannot be gone to now. The step is undone, so that it can be taken later.
    pub fn held(&mut self, back: bool, place: Place) {
        self.missed(back);
        put(if back { &mut self.back } else { &mut self.forward }, place);
    }

    /// For the pages: what the nearest place each way is called.
    #[cfg(test)]
    pub fn told(&self, doc: &str, stage: &Stage) -> Value {
        self.told_over(doc, stage, stage)
    }

    /// The same while the pages show `picture` instead of what is kept. Back says where `go` would lead from there.
    pub fn told_over(&self, doc: &str, stage: &Stage, picture: &Stage) -> Value {
        let near = |place: &&Place| place.open_in(doc, stage, picture);
        let nearest = |places: &[Place]| places.iter().rev().find(near).map(|p| p.title.clone());
        let kept = drafted_away(stage, picture).then(|| Place::of(doc, stage).title);
        json!({"back": kept.or_else(|| nearest(&self.back)), "forward": nearest(&self.forward)})
    }
}

/// What the assistant is still writing has changed the view, and nothing of that is kept yet. Then back is what is
/// kept, if the picture still has all of it: a draft that closes a surface would only take it out of view again.
fn drafted_away(kept: &Stage, picture: &Stage) -> bool {
    let there = kept.shown.iter().all(|id| picture.surface(id).is_some());
    !kept.shown.is_empty() && picture.shown != kept.shown && there
}

fn put(places: &mut Vec<Place>, place: Place) {
    if places.last() != Some(&place) {
        places.push(place);
    }
    if places.len() > KEPT {
        places.remove(0);
    }
}

/// Goes there, for every viewport. The problem is a sentence for the person.
pub fn go(hub: &Hub, to: Go) -> Result<(), String> {
    // One step at a time: a second one begins where the first has arrived.
    static STEP: Mutex<()> = Mutex::new(());
    let _step = STEP.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let back = match to {
        Go::Back => true,
        Go::Forward => false,
        Go::Surface(n) => {
            // The numbers are those of what the person sees, with what the assistant is still writing.
            let stage = hub.picture();
            let surface = n.checked_sub(1).and_then(|i| stage.surfaces.get(i));
            let id = surface.ok_or(format!("There is no surface {n}."))?.id.clone();
            return hub.show(&[id]);
        }
    };
    // Back from what is only written yet is what is kept. It takes nothing from the trail.
    let kept = hub.stage();
    if back && drafted_away(&kept, &hub.picture()) {
        return hub.show(&kept.shown);
    }
    let mut forgot = false;
    loop {
        let (open, _) = hub.doc();
        let picture = hub.picture();
        let Some(place) = hub.trail(|trail, doc, stage| trail.step(back, doc, stage, &picture)) else {
            if forgot {
                // The pages still name a place that is gone.
                hub.retell();
            }
            return Err(NOWHERE.into());
        };
        if place.doc != open {
            match hub.library().open(hub, &place.doc) {
                Ok(_) => {}
                // A document that cannot be opened any more is no place to go, so the next one is tried.
                Err(Problem::Unknown | Problem::Unreadable(_)) => {
                    hub.trail(|trail, _, _| trail.missed(back));
                    forgot = true;
                    continue;
                }
                // It is still there, and so is the way to it: only not now.
                Err(problem) => {
                    hub.trail(|trail, _, _| trail.held(back, place));
                    // The pages may have been told the trail with the step in it, or without a place that is gone.
                    hub.retell();
                    return Err(problem.text());
                }
            }
        }
        let left = place.left(&hub.stage());
        // With none of its surfaces left, the document's own view stands.
        let shown = if left.is_empty() { Ok(()) } else { hub.show(&left) };
        hub.trail(|trail, _, _| trail.arrived());
        return shown;
    }
}

/// The number in "go to two". A transcript writes either form.
fn number(word: &str) -> Option<usize> {
    const WORDS: &str = "one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen \
                         sixteen seventeen eighteen nineteen twenty";
    let spoken = WORDS.split_whitespace().position(|known| known == word).map(|at| at + 1);
    spoken.or_else(|| word.parse().ok().filter(|n| (1..=40).contains(n) && word.len() <= 2))
}

/// Where these words ask to go, if they are all a person said. `words` are in lower case.
pub fn asked(words: &[&str]) -> Option<Go> {
    match words {
        ["back"] => Some(Go::Back),
        ["forward"] => Some(Go::Forward),
        ["go", "to", n] | ["surface", n] => number(n).map(Go::Surface),
        _ => None,
    }
}

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/go/back", post(back)).route("/go/forward", post(forward)).route("/go/canvases", get(canvases))
}

/// The canvases for the switcher. The numbers a person goes by in Home stay as they are.
async fn canvases(State(app): State<Arc<App>>) -> Json<Value> {
    Json(app.hub.library().read(&app.hub))
}

async fn back(State(app): State<Arc<App>>) -> Response {
    gone(&app.hub, Go::Back)
}

async fn forward(State(app): State<Arc<App>>) -> Response {
    gone(&app.hub, Go::Forward)
}

fn gone(hub: &Hub, to: Go) -> Response {
    match go(hub, to) {
        Ok(()) => Json(json!({"doc": hub.doc().0, "shown": hub.stage().shown})).into_response(),
        Err(problem) => (StatusCode::CONFLICT, Json(json!({"problem": problem}))).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stage(shown: &str) -> Stage {
        let open = |id: &str| json!({"op": "open", "surface": id, "module": "board", "title": id.to_uppercase()});
        let mut edits: Vec<Value> = ["a", "b", "c"].into_iter().map(open).collect();
        edits.push(json!({"op": "show", "surfaces": [shown]}));
        crate::stage::tests::stage(json!(edits))
    }

    /// Looks at one surface after the other, staying a second at each.
    fn walk(trail: &mut Trail, start: Instant, surfaces: &[&str]) -> Instant {
        let mut at = start;
        for surface in surfaces {
            at += Duration::from_secs(1);
            trail.saw("main", &stage(surface), at);
        }
        at
    }

    fn step(trail: &mut Trail, back: bool, from: &str) -> Option<String> {
        let place = trail.step(back, "main", &stage(from), &stage(from))?;
        trail.saw("main", &stage(&place.shown[0]), Instant::now() + Duration::from_secs(60));
        trail.arrived();
        Some(place.shown[0].clone())
    }

    #[test]
    fn back_returns_to_where_the_person_was_and_forward_undoes_it() {
        let mut trail = Trail::default();
        walk(&mut trail, Instant::now(), &["a", "b", "c"]);
        assert_eq!(trail.told("main", &stage("c")), json!({"back": "B", "forward": null}));
        assert_eq!(step(&mut trail, true, "c").as_deref(), Some("b"));
        assert_eq!(trail.told("main", &stage("b")), json!({"back": "A", "forward": "C"}));
        assert_eq!(step(&mut trail, true, "b").as_deref(), Some("a"));
        assert_eq!(step(&mut trail, true, "a"), None);
        assert_eq!(step(&mut trail, false, "a").as_deref(), Some("b"));
        assert_eq!(step(&mut trail, false, "b").as_deref(), Some("c"));
        assert_eq!(step(&mut trail, false, "c"), None);
    }

    #[test]
    fn going_somewhere_new_ends_what_was_forward() {
        let mut trail = Trail::default();
        let at = walk(&mut trail, Instant::now(), &["a", "b"]);
        assert_eq!(step(&mut trail, true, "b").as_deref(), Some("a"));
        trail.saw("main", &stage("c"), at + Duration::from_secs(120));
        assert_eq!(trail.told("main", &stage("c")), json!({"back": "A", "forward": null}));
    }

    #[test]
    fn a_surface_that_was_only_passed_is_no_place_to_go_back_to() {
        let mut trail = Trail::default();
        let at = walk(&mut trail, Instant::now(), &["a"]);
        // As with the key that goes through them one after the other.
        trail.saw("main", &stage("b"), at + Duration::from_secs(1));
        trail.saw("main", &stage("c"), at + Duration::from_millis(1200));
        assert_eq!(step(&mut trail, true, "c").as_deref(), Some("a"));
    }

    #[test]
    fn a_place_whose_surfaces_were_closed_is_passed_over() {
        let mut trail = Trail::default();
        walk(&mut trail, Instant::now(), &["a", "b", "c"]);
        let without_b = stage("c").apply(&[json!({"op": "close", "surface": "b"})]).unwrap().stage;
        assert_eq!(trail.told("main", &without_b), json!({"back": "A", "forward": null}));
        let stepped = trail.step(true, "main", &without_b, &without_b);
        assert_eq!(stepped.map(|place| place.shown), Some(vec!["a".to_owned()]));
    }

    #[test]
    fn a_place_that_could_not_be_gone_to_is_forgotten_and_nothing_else_changes() {
        let mut trail = Trail::default();
        let at = walk(&mut trail, Instant::now(), &["a"]);
        trail.saw("other", &stage("b"), at + Duration::from_secs(1));
        trail.saw("main", &stage("c"), at + Duration::from_secs(2));
        let stepped = trail.step(true, "main", &stage("c"), &stage("c"));
        assert_eq!(stepped.map(|place| place.doc).as_deref(), Some("other"));
        trail.missed(true);
        assert_eq!(trail.told("main", &stage("c")), json!({"back": "A", "forward": null}));
    }

    #[test]
    fn only_so_many_places_are_kept() {
        let mut trail = Trail::default();
        let surfaces: Vec<&str> = ["a", "b"].into_iter().cycle().take(2 * KEPT + 5).collect();
        walk(&mut trail, Instant::now(), &surfaces);
        assert_eq!(trail.back.len(), KEPT);
    }

    fn board(id: &str, title: &str) -> Value {
        json!({"op": "open", "surface": id, "module": "board", "title": title})
    }

    fn trail(hub: &Hub) -> Value {
        let message: Value = serde_json::from_str(&hub.watch().0[0]).unwrap();
        message["trail"].clone()
    }

    fn stay(hub: &Hub) {
        hub.trail(|trail, _, _| trail.stay());
    }

    #[test]
    fn whatever_changes_the_view_leaves_a_place_to_go_back_to() {
        let hub = Hub::open(None).unwrap();
        hub.edit(&[board("a", "Form")]).unwrap();
        stay(&hub);
        // Someone else opens a surface, which comes into view.
        hub.edit(&[board("b", "Budget")]).unwrap();
        assert_eq!(trail(&hub), json!({"back": "Form", "forward": null}));
        stay(&hub);
        // What the assistant only writes yet is no place. While it shows, back is what is kept.
        hub.draft(vec![crate::hub::Written { call: hub.begin(), turn: hub.turn(), edits: vec![board("c", "Plan")] }]);
        assert_eq!(trail(&hub), json!({"back": "Budget", "forward": null}));
        hub.draft(vec![]);
        assert_eq!(trail(&hub), json!({"back": "Form", "forward": null}));
        assert_eq!(go(&hub, Go::Back), Ok(()));
        assert_eq!(hub.stage().shown, ["a"]);
        assert_eq!(trail(&hub), json!({"back": null, "forward": "Budget"}));
        assert_eq!(go(&hub, Go::Back), Err(NOWHERE.into()));
        assert_eq!(go(&hub, Go::Forward), Ok(()));
        assert_eq!(hub.stage().shown, ["b"]);
        // By its number, and that is a place like any other.
        stay(&hub);
        assert_eq!(go(&hub, Go::Surface(1)), Ok(()));
        assert_eq!(hub.stage().shown, ["a"]);
        assert_eq!(trail(&hub), json!({"back": "Budget", "forward": null}));
        assert_eq!(go(&hub, Go::Surface(3)), Err("There is no surface 3.".into()));
        assert_eq!(go(&hub, Go::Surface(0)), Err("There is no surface 0.".into()));
    }

    #[test]
    fn back_leads_to_the_canvas_that_was_left_and_passes_over_one_that_is_gone() {
        let folder = std::env::temp_dir().join(format!("gruve-canvas-trail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let library = Arc::new(library::Library::beside(Some(folder.join("canvas.json"))).unwrap());
        let opened = library.resume().unwrap();
        let hub = Hub::with(library, opened);
        hub.edit(&[board("a", "Form"), board("b", "Budget")]).unwrap();
        hub.show(&["a".into()]).unwrap();
        stay(&hub);
        let second = hub.library().create(&hub).unwrap();
        hub.edit(&[board("t", "Trip")]).unwrap();
        stay(&hub);
        let third = hub.library().create(&hub).unwrap();
        hub.edit(&[board("p", "Plan")]).unwrap();
        stay(&hub);
        assert_eq!(trail(&hub), json!({"back": "Trip", "forward": null}));
        // The canvas in between is gone. Back passes over it to the one before, with the surface that was in view.
        std::fs::remove_file(folder.join("canvases").join(format!("{second}.json"))).unwrap();
        assert_eq!(go(&hub, Go::Back), Ok(()));
        assert_eq!((hub.doc().0.as_str(), hub.stage().shown), ("main", vec!["a".to_owned()]));
        assert_eq!(trail(&hub), json!({"back": null, "forward": "Plan"}));
        assert_eq!(go(&hub, Go::Forward), Ok(()));
        assert_eq!(hub.doc().0, third);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_canvas_that_cannot_be_opened_now_stays_a_place_to_go_back_to() {
        let folder = std::env::temp_dir().join(format!("gruve-canvas-trail-held-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let library = Arc::new(library::Library::beside(Some(folder.join("canvas.json"))).unwrap());
        let opened = library.resume().unwrap();
        let hub = Hub::with(library, opened);
        hub.edit(&[board("a", "Form")]).unwrap();
        stay(&hub);
        let second = hub.library().create(&hub).unwrap();
        hub.edit(&[board("t", "Trip")]).unwrap();
        stay(&hub);
        hub.library().create(&hub).unwrap();
        hub.edit(&[board("p", "Plan")]).unwrap();
        stay(&hub);
        // Another canvas has the one in between open.
        let path = folder.join("canvases").join(format!("{second}.json"));
        let lock = crate::hub::lock(&path).unwrap();
        let (_, mut told) = hub.watch();
        let problem = go(&hub, Go::Back).unwrap_err();
        assert!(problem.starts_with("That canvas is open somewhere else"), "{problem}");
        assert_eq!(trail(&hub), json!({"back": "Trip", "forward": null}));
        // A page that listens is told the trail as it is again, whatever it heard on the way.
        let mut last = None;
        while let Ok(message) = told.try_recv() {
            let message = serde_json::from_str::<Value>(&message).unwrap();
            last = if message["type"] == "stage" { Some(message) } else { last };
        }
        assert_eq!(last.unwrap()["trail"], json!({"back": "Trip", "forward": null}));
        drop(lock);
        assert_eq!(go(&hub, Go::Back), Ok(()));
        assert_eq!(hub.doc().0, second);
        assert_eq!(trail(&hub), json!({"back": "Form", "forward": "Plan"}));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn back_and_the_numbers_go_by_what_the_person_sees_while_the_assistant_writes() {
        let hub = Hub::open(None).unwrap();
        hub.edit(&[board("a", "Form"), board("b", "Budget")]).unwrap();
        hub.show(&["a".into()]).unwrap();
        stay(&hub);
        hub.draft(vec![crate::hub::Written { call: hub.begin(), turn: hub.turn(), edits: vec![board("c", "Plan")] }]);
        assert_eq!(hub.view(), ["c"]);
        // The surface that is being written is the third, as the switcher lists it.
        assert_eq!(go(&hub, Go::Surface(2)), Ok(()));
        assert_eq!(hub.view(), ["b"]);
        assert_eq!(go(&hub, Go::Surface(3)), Ok(()));
        assert_eq!(hub.view(), ["c"]);
        // Back from what is only written yet is what is kept, and that is what the pages call it. It takes nothing
        // from the trail.
        assert_eq!(trail(&hub), json!({"back": "Budget", "forward": null}));
        assert_eq!(go(&hub, Go::Back), Ok(()));
        assert_eq!((hub.view(), hub.stage().shown), (vec!["b".to_owned()], vec!["b".to_owned()]));
        assert_eq!(trail(&hub), json!({"back": "Form", "forward": null}));
    }

    #[test]
    fn back_passes_over_what_is_kept_when_the_assistant_is_closing_it() {
        let hub = Hub::open(None).unwrap();
        hub.edit(&[board("a", "Form"), board("b", "Budget"), board("c", "Plan")]).unwrap();
        hub.show(&["a".into()]).unwrap();
        stay(&hub);
        hub.show(&["b".into()]).unwrap();
        stay(&hub);
        let close = vec![json!({"op": "close", "surface": "b"}), json!({"op": "show", "surfaces": ["c"]})];
        hub.draft(vec![crate::hub::Written { call: hub.begin(), turn: hub.turn(), edits: close }]);
        assert_eq!(hub.view(), ["c"]);
        // Budget is kept, but the picture has it no more: going there would show Plan again and call that done.
        assert_eq!(trail(&hub), json!({"back": "Form", "forward": null}));
        assert_eq!(go(&hub, Go::Back), Ok(()));
        assert_eq!(hub.view(), ["a"]);
    }

    #[test]
    fn back_passes_over_a_place_that_the_assistant_is_closing_out_of_view() {
        let hub = Hub::open(None).unwrap();
        hub.edit(&[board("a", "Form"), board("b", "Budget"), board("c", "Plan")]).unwrap();
        for surface in ["a", "b", "c"] {
            hub.show(&[surface.into()]).unwrap();
            stay(&hub);
        }
        assert_eq!(trail(&hub), json!({"back": "Budget", "forward": null}));
        // The view stays on Plan, and Budget goes behind it.
        let close = vec![json!({"op": "close", "surface": "b"})];
        hub.draft(vec![crate::hub::Written { call: hub.begin(), turn: hub.turn(), edits: close }]);
        assert_eq!(hub.view(), ["c"]);
        // Going to Budget would leave Plan in view and call that done.
        assert_eq!(trail(&hub), json!({"back": "Form", "forward": null}));
        assert_eq!(go(&hub, Go::Back), Ok(()));
        assert_eq!(hub.view(), ["a"]);
    }

    #[test]
    fn a_place_that_is_gone_leaves_the_pages_when_back_finds_nowhere_to_go() {
        let folder = std::env::temp_dir().join(format!("gruve-canvas-trail-gone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let library = Arc::new(library::Library::beside(Some(folder.join("canvas.json"))).unwrap());
        let opened = library.resume().unwrap();
        let hub = Hub::with(library, opened);
        // Only passed, so it is no place to go back to.
        hub.edit(&[board("a", "Form")]).unwrap();
        let first = hub.library().create(&hub).unwrap();
        hub.edit(&[board("t", "Trip")]).unwrap();
        stay(&hub);
        hub.library().create(&hub).unwrap();
        hub.edit(&[board("p", "Plan")]).unwrap();
        assert_eq!(trail(&hub), json!({"back": "Trip", "forward": null}));
        std::fs::remove_file(folder.join("canvases").join(format!("{first}.json"))).unwrap();
        let (_, mut told) = hub.watch();
        assert_eq!(go(&hub, Go::Back), Err(NOWHERE.into()));
        // A page that listens hears it, without asking.
        let message: Value = serde_json::from_str(&told.try_recv().unwrap()).unwrap();
        assert_eq!(message["trail"], json!({"back": null, "forward": null}));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn words_that_go_somewhere_are_only_whole_sentences() {
        let asked = |text: &str| {
            let text = text.to_lowercase();
            let words = text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty() && *w != "please");
            asked(&words.collect::<Vec<_>>())
        };
        assert_eq!(asked("Back."), Some(Go::Back));
        assert_eq!(asked("Forward, please"), Some(Go::Forward));
        assert_eq!(asked("Go to two."), Some(Go::Surface(2)));
        assert_eq!(asked("surface 12"), Some(Go::Surface(12)));
        for text in ["go back to the budget chart", "back up the numbers", "go to the two red cards", "surface 0", "go"]
        {
            assert_eq!(asked(text), None, "{text}");
        }
    }
}
