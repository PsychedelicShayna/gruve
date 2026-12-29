//! What the person has on the screen: the camera each page reports, and what that means for the assistant.
//!
//! A report is passive. It says where a page looks, and never that someone uses that page.
//!
//! The words for places, which pointing and geometry reuse:
//! - *surface units*: the coordinates things are laid out in and `at` is given in. x goes right and y down.
//! - *frame*: the rectangle of a surface that a page shows, in surface units, without what the conversation covers.
//! - *zoom*: screen pixels per surface unit.
//! - *size*: the same rectangle on the screen, in pixels, so `size.w == frame.w * zoom`.
//! - *in full*, *in part*, *not*: how much of what a thing draws lies inside the frame.

use std::sync::{Mutex, MutexGuard};

use serde::Deserialize;

use crate::assistant::Page;
use crate::geometry;
use crate::scene::Rect;
use crate::stage::{Stage, Surface};

/// What a page shows of one surface, once its camera has come to rest.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Report {
    pub surface: String,
    /// The part of the surface on the screen. A scene in space has none.
    pub frame: Option<Frame>,
    /// Pixels per surface unit.
    pub zoom: Option<f32>,
    /// The part of the screen that shows it, in pixels.
    pub size: Size,
    /// From where a scene in space is seen.
    pub camera: Option<Camera>,
    /// The person has not moved the camera, so the page keeps everything in view by itself, whatever is painted. The
    /// frame is then only where that was when it was reported.
    #[serde(default)]
    pub fitted: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
pub struct Frame {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
pub struct Size {
    pub w: f32,
    pub h: f32,
}

/// x goes right, y up and z towards the person who looks from the front.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
pub struct Camera {
    /// The point it looks at.
    pub target: [f64; 3],
    /// The angle around the scene, in radians: 0 from the front, a quarter turn from the right.
    pub yaw: f32,
    /// The angle above the floor.
    pub pitch: f32,
    /// How far it is from the target.
    pub far: f64,
    /// The person turned or moved it, so it is not where the scene asked to be seen from. Only then it is worth a word.
    #[serde(default)]
    pub moved: bool,
}

/// Less than this of a thing in the frame counts as out of view, and more than the rest of it as all of it. A shadow or
/// a corner past the edge is not worth a word. A thing that fills at least this much of the frame is in view, however
/// little of it that is: someone close to a large thing sees a part of it, and not nothing.
const EDGE: f32 = 0.06;
/// The painter never fits a surface larger than this.
const LARGEST_FIT: f32 = 1.3;
/// How many times larger or smaller than fitted counts as far in or out. Far in is also larger than any fit.
const FAR: f32 = 2.5;

/// What the pages report, and what the assistant has been told of it.
#[derive(Debug, Default)]
pub struct Sight(Mutex<Seen>);

#[derive(Debug, Default)]
struct Seen {
    /// The pages that reported, the one that did so last at the end.
    pages: Vec<(Page, Vec<Report>)>,
    /// The page whose person last spoke or typed.
    speaker: Option<Page>,
    /// What the assistant was told last, for each surface.
    told: Vec<(String, String)>,
}

impl Seen {
    /// The reports of the page that last spoke or typed, which are none before it has said what it shows. Before anyone
    /// spoke, or after that page went, those of the page that reported last.
    fn reports(&self) -> &[Report] {
        let of = |page: &Page| self.pages.iter().find(|(other, _)| other.is(page));
        let from = self.speaker.as_ref().map_or(self.pages.last(), of);
        from.map_or(&[], |(_, reports)| reports)
    }

    /// What there is to say about each of these surfaces, and whether it matters.
    fn words(&self, stage: &Stage, view: &[String]) -> Vec<(String, String, bool)> {
        let reports = self.reports();
        let on = |id: &String| Some((stage.surface(id)?, reports.iter().find(|report| report.surface == *id)?));
        let seen = view.iter().filter_map(on);
        seen.filter_map(|(surface, report)| {
            let (words, matters) = describe(surface, report)?;
            Some((surface.id.clone(), words, matters))
        })
        .collect()
    }

    /// The scenes among these surfaces that turn by themselves, so that from where one was seen before no longer holds.
    /// What the assistant was told of it is void, and it hears from where it is seen once it stands again, also if that
    /// is the same side.
    fn turned(&mut self, view: &[String]) {
        let turns =
            |report: &Report| report.camera.is_none() && report.frame.is_none() && view.contains(&report.surface);
        let turning: Vec<String> =
            self.reports().iter().filter(|report| turns(report)).map(|r| r.surface.clone()).collect();
        for (surface, words) in &mut self.told {
            if turning.contains(surface) {
                words.clear();
            }
        }
    }
}

impl Sight {
    fn seen(&self) -> MutexGuard<'_, Seen> {
        let mut seen = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        seen.pages.retain(|(page, _)| !page.is_gone());
        if seen.speaker.as_ref().is_some_and(Page::is_gone) {
            seen.speaker = None;
        }
        seen
    }

    /// Keeps what a page shows of one surface, in place of what it showed of it before.
    pub fn keep(&self, page: &Page, report: Report) {
        let mut seen = self.seen();
        let at = seen.pages.iter().position(|(other, _)| other.is(page));
        let (page, mut reports) = at.map_or_else(|| (page.clone(), vec![]), |at| seen.pages.remove(at));
        reports.retain(|other| other.surface != report.surface);
        reports.push(report);
        seen.pages.push((page, reports));
    }

    /// The person at this page spoke or typed, so what it shows is what their words are about.
    pub fn speaks(&self, page: &Page) {
        self.seen().speaker = Some(page.clone());
    }

    /// What the person has on the screen of these surfaces, for whoever asks. Empty if no page has said.
    pub fn look(&self, stage: &Stage, view: &[String]) -> String {
        let words = self.seen().words(stage, view);
        words.into_iter().map(|(_, words, _)| format!("\n{words}")).collect()
    }

    /// The same for the assistant itself. What it reads here it has been told, so `news` goes on from it.
    pub fn tell(&self, stage: &Stage, view: &[String]) -> String {
        let mut seen = self.seen();
        seen.turned(view);
        let words = seen.words(stage, view);
        for (surface, words, matters) in &words {
            seen.told.retain(|(other, _)| other != surface);
            if *matters {
                seen.told.push((surface.clone(), words.clone()));
            }
        }
        words.into_iter().map(|(_, words, _)| format!("\n{words}")).collect()
    }

    /// What the assistant has to hear about it now: only what matters, and only what it has not been told. Once it was
    /// told that something is out of view, it also hears when everything is back.
    pub fn news(&self, stage: &Stage, view: &[String]) -> Vec<String> {
        let mut seen = self.seen();
        seen.turned(view);
        let mut news = Vec::new();
        for (surface, words, matters) in seen.words(stage, view) {
            let told = seen.told.iter().position(|(other, _)| *other == surface);
            if told.is_some_and(|at| seen.told[at].1 == words) || (told.is_none() && !matters) {
                continue;
            }
            seen.told.retain(|(other, _)| *other != surface);
            if matters {
                seen.told.push((surface, words.clone()));
            }
            news.push(words);
        }
        news
    }

    /// What the assistant has been told, to `recall` it later.
    pub fn told(&self) -> Vec<(String, String)> {
        self.seen().told.clone()
    }

    /// The surfaces of which the assistant has been told something else since it had been told this.
    pub fn since(&self, before: &[(String, String)]) -> Vec<String> {
        let seen = self.seen();
        let of = |told: &[(String, String)], id: &String| {
            told.iter().find(|(other, _)| other == id).map(|(_, words)| words.clone())
        };
        let mut surfaces: Vec<&String> = before.iter().chain(&seen.told).map(|(surface, _)| surface).collect();
        surfaces.sort();
        surfaces.dedup();
        surfaces.into_iter().filter(|id| of(before, id) != of(&seen.told, id)).cloned().collect()
    }

    /// Takes the assistant to have been told this and nothing since. Of these surfaces it was told something in between
    /// that it still remembers and that may hold no longer, so of them it hears next how they are seen now, whatever
    /// that is.
    pub fn recall(&self, told: Vec<(String, String)>, again: &[String]) {
        let mut seen = self.seen();
        seen.told = told;
        seen.told.retain(|(surface, _)| !again.contains(surface));
        // No words are ever empty, so whatever there is to say about them is news.
        seen.told.extend(again.iter().map(|surface| (surface.clone(), String::new())));
    }

    /// What the page whose view counts shows of this surface, if it has said.
    pub fn report(&self, surface: &str) -> Option<Report> {
        self.seen().reports().iter().find(|report| report.surface == surface).cloned()
    }

    /// The page whose view counts: the one whose person last spoke or typed, and before anyone did, or after that page
    /// went, the one that reported last. `None` if no page that is still there has said what it shows.
    pub fn viewer(&self) -> Option<Page> {
        let seen = self.seen();
        seen.speaker.clone().or_else(|| seen.pages.last().map(|(page, _)| page.clone()))
    }

    /// For an assistant that has been told nothing yet.
    pub fn forget(&self) {
        self.seen().told.clear();
    }

    /// Another document was opened. What the pages showed of the one before says nothing about this one, also where a
    /// surface has the same name. The pages stay, and say anew what they show.
    pub fn put_away(&self) {
        let mut seen = self.seen();
        seen.told.clear();
        seen.pages.iter_mut().for_each(|(_, reports)| reports.clear());
    }
}

/// How much of a thing a frame shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Within {
    Full,
    Part,
    Not,
}

impl Within {
    /// As it is said after a thing: `in full`, `in part`, `not in view`.
    pub fn words(self) -> &'static str {
        match self {
            Within::Full => "in full",
            Within::Part => "in part",
            Within::Not => "not in view",
        }
    }
}

/// How much of what is drawn in `rect` a page with this report shows. `None` for a report without a frame, which is
/// one of a scene in space.
pub fn within(rect: &Rect, report: &Report) -> Option<Within> {
    let frame = report.frame?;
    let frame = Rect::new(frame.x, frame.y, frame.w, frame.h);
    Some(match geometry::share(rect, &frame) {
        // A view that fits itself shows everything, also what was painted after it reported.
        _ if report.fitted => Within::Full,
        share if share > 1.0 - EDGE => Within::Full,
        share if share < EDGE && geometry::cover(rect, &frame) < EDGE => Within::Not,
        _ => Within::Part,
    })
}

/// A sentence about what a page shows of a surface, and whether the assistant would guess wrong without it.
fn describe(surface: &Surface, report: &Report) -> Option<(String, bool)> {
    let id = &surface.id;
    if let Some(Camera { yaw, pitch, moved, .. }) = report.camera {
        let turns = (yaw.to_degrees().rem_euclid(360.0) + 180.0).rem_euclid(360.0) - 180.0;
        let side = match turns.round() as i32 {
            0 => "from the front".to_owned(),
            180 | -180 => "from the back".to_owned(),
            degrees if degrees > 0 => format!("from {degrees}° to the right of the front"),
            degrees => format!("from {}° to the left of the front", -degrees),
        };
        let above = pitch.to_degrees();
        return Some((format!("The person sees `{id}` {side}, {above:.0}° above the floor."), moved));
    }
    let zoom = report.zoom?;
    let scene = surface.module().paint(surface);
    // A link is in view as far as its ends are, and says nothing more.
    let numbered = |id: &str| surface.thing(id).filter(|thing| !thing.is_link()).map(|thing| thing.n);
    let seen = |(id, rect): (&str, Rect)| Some((numbered(id)?, within(&rect, report)?));
    let mut things: Vec<(u32, Within)> = geometry::of_things(&scene).into_iter().filter_map(seen).collect();
    if things.is_empty() {
        return None;
    }
    things.sort_by_key(|(n, _)| *n);
    let numbers = |which: Within| runs(&things.iter().map(|(n, seen)| (*n, *seen == which)).collect::<Vec<_>>());
    let (full, part, out) = (numbers(Within::Full), numbers(Within::Part), numbers(Within::Not));
    let fitted =
        (report.size.w / scene.bounds.w.max(1.0)).min(report.size.h / scene.bounds.h.max(1.0)).min(LARGEST_FIT);
    let zoomed = match zoom / fitted {
        _ if report.fitted => "",
        // At its natural size a large surface is only seen in part, which the numbers say already.
        scale if scale >= FAR && zoom > LARGEST_FIT => " They are zoomed far in.",
        scale if scale <= 1.0 / FAR => " They are zoomed far out, so everything is small.",
        _ => "",
    };
    let sees = match (&full, &part) {
        (None, None) => "none of its things, only an empty part of it".to_owned(),
        (Some(full), None) => format!("{full} in full"),
        (None, Some(part)) => format!("{part} in part"),
        (Some(full), Some(part)) => format!("{full} in full and {part} in part"),
    };
    let words = match (&out, &part) {
        (None, None) => format!("On `{id}` the person sees everything.{zoomed}"),
        (None, _) => format!("On `{id}` the person sees {sees}.{zoomed}"),
        (Some(out), _) if full.is_none() && part.is_none() => {
            format!("On `{id}` the person sees {sees}. Out of view: {out}.{zoomed}")
        }
        (Some(out), _) => format!("On `{id}` the person sees {sees}, and not {out}.{zoomed}"),
    };
    Some((words, out.is_some() || part.is_some() || !zoomed.is_empty()))
}

/// The numbers that are meant, in words: `#1 to #3, #7`. A run goes on as long as no number between is left out, whether
/// or not the numbers follow each other.
fn runs(numbers: &[(u32, bool)]) -> Option<String> {
    let mut parts = Vec::new();
    for run in numbers.chunk_by(|a, b| a.1 == b.1).filter(|run| run[0].1) {
        let (first, last) = (run[0].0, run[run.len() - 1].0);
        parts.push(match run.len() {
            1 => format!("#{first}"),
            2 => format!("#{first}, #{last}"),
            _ => format!("#{first} to #{last}"),
        });
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::stage::tests::stage;

    /// Three cards in a row, 400 apart.
    fn board() -> Stage {
        stage(json!([
            {"op": "open", "surface": "s", "module": "board", "title": "Sign-up"},
            {"kind": "card", "id": "a", "title": "Form", "at": [0, 0]},
            {"kind": "card", "id": "b", "title": "Confirm", "at": [400, 0]},
            {"kind": "card", "id": "c", "title": "Welcome", "at": [800, 0]},
            {"kind": "link", "id": "l", "from": "a", "to": "c"},
        ]))
    }

    /// A page 1200 by 800 pixels that looks at this point of `s`.
    fn looks_at([x, y]: [f32; 2], zoom: f32) -> Report {
        let (w, h) = (1200.0 / zoom, 800.0 / zoom);
        let report = json!({
            "type": "viewport", "surface": "s", "zoom": zoom, "size": {"w": 1200, "h": 800},
            "frame": {"x": x - w / 2.0, "y": y - h / 2.0, "w": w, "h": h},
        });
        serde_json::from_value(report).unwrap()
    }

    fn view() -> Vec<String> {
        vec!["s".to_owned()]
    }

    #[test]
    fn what_a_reading_told_shows_afterwards_and_is_said_again_after_it_is_taken_back() {
        let (sight, stage, (page, _open)) = (Sight::default(), board(), Page::new());
        let before = sight.told();
        // Nothing was reported, so reading tells nothing.
        sight.tell(&stage, &view());
        assert!(sight.since(&before).is_empty());
        // A report that comes just before the reading is taken by it, and only this shows that.
        sight.keep(&page, looks_at([5000.0, 0.0], 1.0));
        assert!(sight.tell(&stage, &view()).contains("none of its things"));
        assert_eq!(sight.since(&before), view());
        // They look at all of it again. One who was told of the empty part hears that, though it was taken back.
        let fitted = json!({"surface": "s", "zoom": 1, "size": {"w": 1200, "h": 800}, "fitted": true,
            "frame": {"x": 0, "y": 0, "w": 1200, "h": 800}});
        sight.keep(&page, serde_json::from_value(fitted).unwrap());
        sight.recall(before.clone(), &[]);
        assert!(sight.news(&stage, &view()).is_empty());
        sight.recall(before, &view());
        assert_eq!(sight.news(&stage, &view()), ["On `s` the person sees everything."]);
        assert!(sight.news(&stage, &view()).is_empty());
    }

    #[test]
    fn the_assistant_hears_what_is_in_view_only_when_it_could_guess_wrong() {
        let (sight, stage) = (Sight::default(), board());
        let (page, _own) = Page::new();
        assert_eq!(sight.news(&stage, &view()), [""; 0]);
        // Everything fits.
        sight.keep(&page, looks_at([400.0, 0.0], 1.0));
        assert_eq!(sight.news(&stage, &view()), [""; 0]);
        assert_eq!(sight.look(&stage, &view()), "\nOn `s` the person sees everything.");
        // Moved to the right, the first card is gone and the second is cut by the edge.
        sight.keep(&page, looks_at([1000.0, 0.0], 1.0));
        let moved = "On `s` the person sees #3 in full and #2 in part, and not #1.";
        assert_eq!(sight.news(&stage, &view()), [moved]);
        // It is told once.
        assert_eq!(sight.news(&stage, &view()), [""; 0]);
        assert_eq!(sight.look(&stage, &view()), format!("\n{moved}"));
        // Close to the card in the middle.
        sight.keep(&page, looks_at([400.0, 0.0], 4.0));
        let close = "On `s` the person sees #2 in full, and not #1, #3. They are zoomed far in.";
        assert_eq!(sight.news(&stage, &view()), [close]);
        // What it was told no longer holds, so it hears that, too.
        sight.keep(&page, looks_at([400.0, 0.0], 1.0));
        assert_eq!(sight.news(&stage, &view()), ["On `s` the person sees everything."]);
        assert_eq!(sight.news(&stage, &view()), [""; 0]);
        // An assistant that starts afresh has to hear it again.
        sight.keep(&page, looks_at([5000.0, 0.0], 1.0));
        let nothing = "On `s` the person sees none of its things, only an empty part of it. Out of view: #1 to #3.";
        assert_eq!(sight.news(&stage, &view()), [nothing]);
        sight.forget();
        assert_eq!(sight.news(&stage, &view()), [nothing]);
        // So close that the card in the middle fills the screen: that is a part of it, and not nothing.
        sight.keep(&page, looks_at([400.0, 0.0], 40.0));
        let inside = "On `s` the person sees #2 in part, and not #1, #3. They are zoomed far in.";
        assert_eq!(sight.news(&stage, &view()), [inside]);
        // Far away, everything is there and small.
        sight.keep(&page, looks_at([400.0, 0.0], 0.2));
        let small = "On `s` the person sees everything. They are zoomed far out, so everything is small.";
        assert_eq!(sight.news(&stage, &view()), [small]);
        // What is not in view is not described.
        assert_eq!(sight.news(&stage, &["other".to_owned()]), [""; 0]);
    }

    #[test]
    fn what_the_assistant_reads_when_it_looks_counts_as_told() {
        let (sight, stage) = (Sight::default(), board());
        let (page, _own) = Page::new();
        sight.keep(&page, looks_at([1000.0, 0.0], 1.0));
        let moved = "\nOn `s` the person sees #3 in full and #2 in part, and not #1.";
        // A script that looks takes nothing away from the assistant.
        assert_eq!(sight.look(&stage, &view()), moved);
        assert_eq!(sight.tell(&stage, &view()), moved);
        assert_eq!(sight.news(&stage, &view()), [""; 0]);
        // It believes that now, so it hears when that is over.
        sight.keep(&page, looks_at([400.0, 0.0], 1.0));
        assert_eq!(sight.news(&stage, &view()), ["On `s` the person sees everything."]);
        // And what it read as everything is no longer what it was told before.
        sight.keep(&page, looks_at([1000.0, 0.0], 1.0));
        assert_eq!(sight.news(&stage, &view()).len(), 1);
        sight.keep(&page, looks_at([400.0, 0.0], 1.0));
        assert_eq!(sight.tell(&stage, &view()), "\nOn `s` the person sees everything.");
        sight.keep(&page, looks_at([1000.0, 0.0], 1.0));
        assert_eq!(sight.news(&stage, &view()).len(), 1);
    }

    #[test]
    fn a_view_that_fits_itself_shows_what_is_painted_after_its_report() {
        let (sight, (page, _own)) = (Sight::default(), Page::new());
        let mut report = looks_at([400.0, 0.0], 1.0);
        report.fitted = true;
        sight.keep(&page, report.clone());
        let wider = stage(json!([
            {"op": "open", "surface": "s", "module": "board", "title": "Sign-up"},
            {"kind": "card", "id": "a", "title": "Form", "at": [0, 0]},
            {"kind": "card", "id": "b", "title": "Confirm", "at": [5000, 0]},
        ]));
        assert_eq!(sight.look(&wider, &view()), "\nOn `s` the person sees everything.");
        // Once the person has moved it, it stays where it is.
        report.fitted = false;
        sight.keep(&page, report);
        assert_eq!(sight.look(&wider, &view()), "\nOn `s` the person sees #1 in full, and not #2.");
    }

    #[test]
    fn of_several_pages_the_one_that_spoke_last_counts() {
        let (sight, stage) = (Sight::default(), board());
        let ((one, own), (other, _others)) = (Page::new(), Page::new());
        sight.keep(&one, looks_at([400.0, 0.0], 4.0));
        sight.keep(&other, looks_at([400.0, 0.0], 1.0));
        // Nobody spoke yet, so the page that reported last is the best guess.
        assert_eq!(sight.look(&stage, &view()), "\nOn `s` the person sees everything.");
        sight.speaks(&one);
        // Looking around in the other one changes nothing about that.
        sight.keep(&other, looks_at([400.0, 0.0], 1.0));
        assert!(sight.look(&stage, &view()).contains("zoomed far in"));
        drop(own);
        assert_eq!(sight.look(&stage, &view()), "\nOn `s` the person sees everything.");
        // A page that speaks before it has said what it shows is not described by what another one shows.
        let (new, _news) = Page::new();
        sight.speaks(&new);
        assert_eq!(sight.look(&stage, &view()), "");
    }

    #[test]
    fn a_scene_in_space_is_described_by_where_it_is_seen_from() {
        let stage = stage(json!([
            {"op": "open", "surface": "s", "module": "space", "title": "Model"},
            {"kind": "box", "id": "a", "size": [1, 1, 1]},
        ]));
        let (sight, (page, _own)) = (Sight::default(), Page::new());
        let seen = |moved: bool| {
            let camera = json!({"target": [0, 0, 0], "yaw": -0.7, "pitch": 0.35, "far": 4, "moved": moved});
            let report = json!({"surface": "s", "size": {"w": 1200, "h": 800}, "camera": camera});
            sight.keep(&page, serde_json::from_value(report).unwrap());
            sight.news(&stage, &view())
        };
        assert_eq!(seen(false), [""; 0]);
        assert_eq!(seen(true), ["The person sees `s` from 40° to the left of the front, 20° above the floor."]);
        // When it starts to turn by itself the page takes that back.
        sight.keep(&page, serde_json::from_value(json!({"surface": "s", "size": {"w": 1200, "h": 800}})).unwrap());
        assert_eq!(sight.look(&stage, &view()), "");
        // The assistant looked while it turned, so the side it knew is void: stopped there again, it hears it again.
        assert_eq!(sight.news(&stage, &view()), [""; 0]);
        assert_eq!(seen(true).len(), 1);
        // A turn it never looked at changes nothing for it.
        sight.keep(&page, serde_json::from_value(json!({"surface": "s", "size": {"w": 1200, "h": 800}})).unwrap());
        assert_eq!(seen(true), [""; 0]);
    }

    #[test]
    fn numbers_are_named_in_runs() {
        let of = |numbers: &[(u32, bool)]| runs(numbers).unwrap_or_default();
        assert_eq!(of(&[(1, true), (2, true), (3, true), (5, false), (7, true)]), "#1 to #3, #7");
        // Number 4 is gone from the surface, so nothing is left out between 3 and 5.
        assert_eq!(of(&[(1, false), (3, true), (5, true), (6, true)]), "#3 to #6");
        assert_eq!(of(&[(1, true), (2, true)]), "#1, #2");
        assert_eq!(of(&[(1, false)]), "");
    }
}
