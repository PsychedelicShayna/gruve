//! The laser pointer: strokes a person draws over the canvas to show something, and what they mean for the assistant.
//!
//! A stroke is no part of the canvas. It is neither saved nor undone, and it fades. What stays of it is what the
//! assistant is told with the next words: which of three plain shapes it was, and what it met. That is said as facts,
//! in the words of `viewport`: *surface units*, with *zoom* as the screen pixels per unit at which it was drawn.
//! - a *point*: a mark too small to be a line, at a thing or at an empty place;
//! - a *loop*: a line that comes back to where it began, around things, around a spot inside one, or around nothing;
//! - an open *stroke*: where it begins and ends, and what it passes through or runs along the bottom of.
//!
//! What a stroke means beyond that, an arrow or an underline or something crossed out, is for the assistant to join
//! with what the person says. All measures are screen pixels or shares of the stroke itself, so a rough hand does at
//! any zoom.

use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::geometry;
use crate::hub::Hub;
use crate::scene::Rect;
use crate::stage::{Stage, Surface};

/// The colours a stroke can have, by their palette name, and how a person calls them. One per drag, in this order.
const COLOURS: [(&str, &str); 6] = [
    ("leaf", "green"),
    ("rose", "pink"),
    ("amber", "yellow"),
    ("sky", "blue"),
    ("coral", "orange"),
    ("violet", "purple"),
];
/// How long strokes wait for words after the last one was drawn. The page lets them glow for as long.
const WAIT: Duration = Duration::from_secs(60);
/// How many points a stroke has at most. The page thins it out to that.
const POINTS: usize = 64;

/// A mark smaller than this, in pixels, is a point.
const POINT: f32 = 24.0;
/// How far from a thing, in pixels, a point or the end of a stroke still means it.
const NEAR_POINT: f32 = 16.0;
const NEAR_END: f32 = 12.0;
/// A loop may stay open by this share of the diagonal of the box around it, so that a fifth of an oval can be missing
/// also along its flat side. It has to enclose this share of that box: a scribble comes back to its beginning, too,
/// and encloses next to nothing.
const GAP: f32 = 0.5;
const ENCLOSED: f32 = 0.2;
/// How far around an empty loop, in pixels, things count as near it.
const AROUND: f32 = 80.0;

/// Something a stroke can mean: a thing, or a part of one, and the box around what is drawn of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub name: Name,
    pub rect: Rect,
}

/// A thing by its id, or a part of it in the thing's own words. Ids stay true when numbers are told later.
#[derive(Clone, Debug, PartialEq)]
pub struct Name {
    pub thing: String,
    pub part: Option<String>,
}

/// Where a stroke begins or ends, or where a point is.
#[derive(Clone, Debug, PartialEq)]
pub enum End {
    At(Name),
    Place([f32; 2]),
}

/// What a stroke did, as facts.
#[derive(Clone, Debug, PartialEq)]
pub enum Reading {
    Point(End),
    /// A loop with these inside it.
    Around(Vec<Name>),
    /// A loop that lies inside one thing.
    Spot(Name),
    /// A loop around nothing, and what is close to it.
    Region {
        near: Vec<Name>,
    },
    /// An open stroke: its ends, what it passes through between them, and what it runs along the bottom of.
    Stroke {
        from: End,
        to: End,
        through: Vec<Name>,
        under: Option<Name>,
    },
    /// A stroke over a scene in space, where only the page knows what was under it.
    Over(Vec<Name>),
}

fn bounds(points: &[[f32; 2]]) -> Rect {
    Rect::around(points.iter().map(|[x, y]| Rect::new(*x, *y, 0.0, 0.0))).unwrap_or_default()
}

fn apart(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// The area the closed line encloses. Measured from its first point, or a loop far from the origin would lose it.
fn enclosed(points: &[[f32; 2]]) -> f32 {
    let Some(&[x, y]) = points.first() else { return 0.0 };
    let next = points.iter().cycle().skip(1);
    let twice = points.iter().zip(next).map(|(a, b)| (a[0] - x) * (b[1] - y) - (b[0] - x) * (a[1] - y));
    (twice.sum::<f32>() / 2.0).abs()
}

/// Whether the closed line goes round a place. What it goes round twice is inside as well: that is emphasis.
fn inside(points: &[[f32; 2]], [x, y]: [f32; 2]) -> bool {
    let next = points.iter().cycle().skip(1);
    let crossing = |(a, b): (&[f32; 2], &[f32; 2])| {
        let right = (a[1] > y) != (b[1] > y) && x < a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
        if !right {
            0
        } else if b[1] > a[1] {
            1
        } else {
            -1
        }
    };
    points.iter().zip(next).map(crossing).sum::<i32>() != 0
}

/// How many times the line goes round a place.
fn turns(points: &[[f32; 2]], [x, y]: [f32; 2]) -> f32 {
    use std::f32::consts::TAU;
    let angle = |at: &[f32; 2]| (at[1] - y).atan2(at[0] - x);
    let step = |pair: &[[f32; 2]]| {
        let turned = angle(&pair[1]) - angle(&pair[0]);
        turned - TAU * (turned / TAU).round()
    };
    (points.windows(2).map(step).sum::<f32>() / TAU).abs()
}

/// How far the line runs inside a rectangle, and the first of its segments that does.
fn run(points: &[[f32; 2]], rect: &Rect) -> (f32, usize) {
    let (mut all, mut first) = (0.0, usize::MAX);
    for (at, pair) in points.windows(2).enumerate() {
        let ([x, y], [dx, dy]) = (pair[0], [pair[1][0] - pair[0][0], pair[1][1] - pair[0][1]]);
        let (mut from, mut to) = (0.0f32, 1.0f32);
        // Each side cuts off the part of the segment that is beyond it.
        for (step, room) in [(-dx, x - rect.x), (dx, rect.right() - x), (-dy, y - rect.y), (dy, rect.bottom() - y)] {
            if step == 0.0 {
                if room < 0.0 {
                    to = -1.0;
                }
            } else if step < 0.0 {
                from = from.max(room / step);
            } else {
                to = to.min(room / step);
            }
        }
        if to > from {
            all += (to - from) * dx.hypot(dy);
            first = first.min(at);
        }
    }
    (all, first)
}

fn area(rect: &Rect) -> f32 {
    rect.w * rect.h
}

/// Without the parts of things that are named themselves.
fn whole<'a>(targets: impl IntoIterator<Item = &'a Target>) -> Vec<Name> {
    let all: Vec<&Name> = targets.into_iter().map(|target| &target.name).collect();
    let named = |thing: &str| all.iter().any(|name| name.part.is_none() && name.thing == thing);
    all.iter().filter(|name| name.part.is_none() || !named(&name.thing)).map(|name| (*name).clone()).collect()
}

/// What a place means: the smallest target it is in or near, so a part before its thing and a card before its group.
fn meant(at: [f32; 2], reach: f32, targets: &[Target]) -> Option<&Target> {
    let close = targets.iter().filter(|target| target.rect.grow(reach).contains(at));
    close.min_by(|a, b| area(&a.rect).total_cmp(&area(&b.rect)))
}

/// Reads a stroke against what was drawn under it. `points` are in surface units and `zoom` is the screen pixels per
/// unit at which it was drawn.
pub fn read(points: &[[f32; 2]], zoom: f32, targets: &[Target]) -> Reading {
    let (Some(&first), Some(&last)) = (points.first(), points.last()) else { return Reading::Over(vec![]) };
    let units = |pixels: f32| pixels / zoom;
    let end =
        |at, reach| meant(at, units(reach), targets).map_or(End::Place(at), |target| End::At(target.name.clone()));
    let all = bounds(points);
    let across = all.w.hypot(all.h);
    if across < units(POINT) {
        return Reading::Point(end(all.center(), NEAR_POINT));
    }
    let gap = apart(first, last);
    // A hand that goes round more than once stops anywhere, so its ends say nothing about whether it is a loop.
    let closes = gap <= GAP * across || turns(points, all.center()) >= 1.0;
    let held = enclosed(points);
    if closes && held > 0.0 && held >= ENCLOSED * area(&all) {
        // Most of a thing has to be inside, and its middle: a loop drawn in a hurry cuts corners.
        let probes = |rect: &Rect| {
            let at = [1.0 / 6.0, 0.5, 5.0 / 6.0];
            at.into_iter().flat_map(move |v| at.map(|u| [rect.x + u * rect.w, rect.y + v * rect.h])).collect::<Vec<_>>()
        };
        let holds = |target: &&Target| {
            let rect = &target.rect;
            inside(points, rect.center()) && probes(rect).into_iter().filter(|at| inside(points, *at)).count() >= 6
        };
        let held = whole(targets.iter().filter(holds));
        if !held.is_empty() {
            return Reading::Around(held);
        }
        let within =
            |target: &&Target| target.rect.contains(all.center()) && geometry::share(&all, &target.rect) >= 0.7;
        let spot = targets.iter().filter(within).min_by(|a, b| area(&a.rect).total_cmp(&area(&b.rect)));
        if let Some(target) = spot {
            return Reading::Spot(target.name.clone());
        }
        let reach = all.grow(units(AROUND));
        return Reading::Region { near: whole(targets.iter().filter(|target| target.rect.overlaps(&reach))) };
    }
    let ends = [meant(first, units(NEAR_END), targets), meant(last, units(NEAR_END), targets)];
    let things = || targets.iter().filter(|target| target.name.part.is_none());
    // Level and nearly straight, at the bottom of a thing or just below it, and as wide as much of it.
    let length: f32 = points.windows(2).map(|pair| apart(pair[0], pair[1])).sum();
    let level = gap >= 0.8 * length && (last[1] - first[1]).abs() <= 0.3 * (last[0] - first[0]).abs();
    let height = points.iter().map(|[_, y]| y).sum::<f32>() / points.len() as f32;
    let along = |target: &&Target| {
        let rect = &target.rect;
        let shared = all.right().min(rect.right()) - all.x.max(rect.x);
        let low = height >= rect.bottom() - 0.25 * rect.h && height <= rect.bottom() + units(30.0);
        level && low && shared >= 0.5 * all.w.min(rect.w)
    };
    let nearest =
        |a: &&Target, b: &&Target| (a.rect.bottom() - height).abs().total_cmp(&(b.rect.bottom() - height).abs());
    let under = things().filter(along).min_by(nearest);
    // What an end lies in is where the stroke begins or ends, and not something it passes through on its way.
    let surrounds = |outer: &Rect, inner: &Rect| geometry::share(inner, outer) >= 0.99;
    let is_end = |target: &Target| {
        ends.iter().flatten().any(|end| end.name.thing == target.name.thing || surrounds(&target.rect, &end.rect))
    };
    let mut through: Vec<(usize, &Target)> = things()
        .filter(|target| !is_end(target) && under.is_none_or(|under| under.name != target.name))
        .filter_map(|target| {
            let (inside, first) = run(points, &target.rect);
            let short = target.rect.w.min(target.rect.h);
            (short > 0.0 && inside >= 0.5 * short).then_some((first, target))
        })
        .collect();
    through.sort_by_key(|(first, _)| *first);
    Reading::Stroke {
        from: end(first, NEAR_END),
        to: end(last, NEAR_END),
        through: through.into_iter().map(|(_, target)| target.name.clone()).collect(),
        under: under.map(|target| target.name.clone()),
    }
}

/// What a stroke on a surface can mean: every thing that is not a link, as large as it is drawn, and every part.
fn targets(surface: &Surface) -> Option<Vec<Target>> {
    let scene = surface.module().paint(surface);
    if scene.space.is_some() {
        return None;
    }
    let whole = |id: &str| surface.thing(id).is_some_and(|thing| !thing.is_link());
    let of = |(id, rect): (&str, Rect)| Target { name: Name { thing: id.to_owned(), part: None }, rect };
    let mut all: Vec<Target> = geometry::of_things(&scene).into_iter().filter(|(id, _)| whole(id)).map(of).collect();
    for node in &scene.nodes {
        let (Some(thing), Some(part), Some(rect)) = (&node.thing, &node.part, geometry::of_node(node)) else {
            continue;
        };
        if !whole(thing) {
            continue;
        }
        let name = Name { thing: thing.clone(), part: Some(part.clone()) };
        match all.iter_mut().find(|other| other.name == name) {
            Some(other) => other.rect = other.rect.union(&rect),
            None => all.push(Target { name, rect }),
        }
    }
    Some(all)
}

/// "a", "a and b", "a, b and c".
fn list(names: &[Name], name: &dyn Fn(&Name) -> String) -> String {
    let all: Vec<String> = names.iter().map(name).collect();
    match &all[..] {
        [] => String::new(),
        [one] => one.clone(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

/// A reading in words: the shape, and what it did. `places` says where an empty place is, for whoever cannot see it.
fn words(reading: &Reading, name: &dyn Fn(&Name) -> String, places: bool) -> (&'static str, String) {
    let place = |[x, y]: &[f32; 2]| if places { format!(" at ({x:.0}, {y:.0})") } else { String::new() };
    let end = |end: &End| match end {
        End::At(at) => name(at),
        End::Place(at) => format!("an empty place{}", place(at)),
    };
    match reading {
        Reading::Point(at) => ("a point", format!("at {}", end(at))),
        Reading::Around(held) => ("a loop", format!("around {}", list(held, name))),
        Reading::Spot(thing) => ("a loop", format!("around a spot inside {}", name(thing))),
        Reading::Region { near } if near.is_empty() => ("a loop", "around an empty region".into()),
        Reading::Region { near } => ("a loop", format!("around an empty region near {}", list(near, name))),
        Reading::Over(met) if met.is_empty() => ("a stroke", "over nothing in particular".into()),
        Reading::Over(met) => ("a stroke", format!("over {}", list(met, name))),
        Reading::Stroke { from, to, through, under } => {
            let of = |end: &End, thing: &str| matches!(end, End::At(at) if at.thing != thing);
            // A line along the bottom of a thing begins and ends there, which says nothing more.
            let along = under.as_ref().filter(|under| !of(from, &under.thing) && !of(to, &under.thing));
            let mut rest = match (from, to) {
                _ if along.is_some() => String::new(),
                (End::At(a), End::At(b)) if a == b => format!("inside {}", name(a)),
                (End::Place(a), End::Place(b)) if through.is_empty() && under.is_none() => {
                    let ends =
                        if places { format!(", from{} to{}", &place(a)[3..], &place(b)[3..]) } else { String::new() };
                    format!("through empty space{ends}")
                }
                _ => format!("from {} to {}", end(from), end(to)),
            };
            if let Some(under) = under {
                let sep = if rest.is_empty() { "" } else { ", " };
                rest += &format!("{sep}along the bottom edge of {}", name(under));
            }
            if !through.is_empty() {
                rest += &format!(", through {}", list(through, name));
            }
            ("a stroke", rest)
        }
    }
}

/// What a page sends when a stroke was drawn, or when all of them are taken back.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Sent {
    /// The page's own name for the stroke.
    id: String,
    surface: String,
    /// A palette name.
    color: String,
    /// Pixels per surface unit when it was drawn. A scene in space has none.
    zoom: Option<f32>,
    /// In surface units. For a scene in space, in pixels of the page, which mean nothing to anyone else.
    points: Vec<[f32; 2]>,
    /// The things of a scene in space that the stroke met on the screen, in order.
    over: Vec<String>,
    /// Takes back every stroke that still waits.
    wipe: bool,
}

/// A stroke that was drawn, until it has been told and nobody can see it any more.
#[derive(Clone, Debug)]
struct Mark {
    id: String,
    surface: String,
    /// How a person calls its colour.
    colour: &'static str,
    reading: Reading,
    /// In surface units. A stroke over a scene in space has none.
    bounds: Option<Rect>,
    drawn: Instant,
    told: bool,
    /// What the pages were told about it, to tell them again.
    shown: Value,
}

/// The outline of the stroke that was drawn last, for whoever wants to cut along it.
#[derive(Clone, Debug, PartialEq)]
pub struct Outline {
    pub surface: String,
    /// In surface units.
    pub bounds: Rect,
    /// Whether it was a loop.
    pub closed: bool,
}

/// The strokes that wait to be told. They are no part of the canvas: nothing here is saved or undone.
#[derive(Debug, Default)]
pub struct Marks(Mutex<Kept>);

#[derive(Debug, Default)]
struct Kept {
    marks: Vec<Mark>,
    last: Option<Outline>,
}

impl Kept {
    /// One drawing of several strokes stays together: all of them wait until the last one is too old.
    fn fresh(&mut self, now: Instant) {
        let newest = self.marks.iter().map(|mark| mark.drawn).max();
        if newest.is_some_and(|newest| now.saturating_duration_since(newest) > WAIT) {
            self.marks.clear();
        }
    }
}

impl Marks {
    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Reads a stroke against the canvas as it is now, which is what the person drew on, and keeps it. Returns what
    /// every page has to hear: the stroke with what it reads as, and the strokes it pushed out.
    fn keep(&self, stage: &Stage, sent: Sent, now: Instant) -> Result<(Value, Vec<String>), String> {
        let Sent { id, surface, color, zoom, points, over, .. } = sent;
        let on = stage.surface(&surface).ok_or_else(|| format!("there is no surface `{surface}`"))?;
        let colour =
            COLOURS.iter().find(|(name, _)| *name == color).ok_or("a stroke needs one of the laser's colours")?.1;
        let sound = points.len() <= POINTS && points.iter().flatten().all(|v| v.is_finite());
        if id.is_empty() || id.len() > 40 || !sound {
            return Err("that is no stroke of the laser pointer".into());
        }
        let (reading, bounds) = match (targets(on), zoom) {
            (Some(targets), Some(zoom)) if zoom.is_finite() && zoom > 0.0 && !points.is_empty() => {
                (read(&points, zoom, &targets), Some(bounds(&points)))
            }
            (Some(_), _) => return Err("a stroke needs its points and the zoom it was drawn at".into()),
            (None, _) => {
                let mut met: Vec<Name> = Vec::new();
                for thing in over.into_iter().filter(|id| on.thing(id).is_some_and(|thing| !thing.is_link())).take(12) {
                    if met.iter().all(|other| other.thing != thing) {
                        met.push(Name { thing, part: None });
                    }
                }
                (Reading::Over(met), None)
            }
        };
        let closed = matches!(reading, Reading::Around(_) | Reading::Spot(_) | Reading::Region { .. });
        let number =
            |name: &Name| on.thing(&name.thing).map_or_else(|| "something".to_owned(), |thing| format!("#{}", thing.n));
        let reads = format!("{}: {}", capital(colour), words(&reading, &number, false).1);
        let shown = json!({
            "type": "laser",
            "stroke": {"id": id, "surface": surface, "color": color, "zoom": zoom, "points": points},
            "reads": reads,
            "bounds": bounds,
            "closed": closed,
        });
        let mut kept = self.kept();
        kept.fresh(now);
        // "The green one" is always one stroke.
        let pushed = |mark: &Mark| mark.colour == colour || mark.id == id;
        let gone = kept.marks.iter().filter(|mark| pushed(mark)).map(|mark| mark.id.clone()).collect();
        kept.marks.retain(|mark| !pushed(mark));
        // A stroke over a scene in space has no outline, and the one before it is no longer the last.
        kept.last = bounds.map(|bounds| Outline { surface: surface.clone(), bounds, closed });
        kept.marks.push(Mark { id, surface, colour, reading, bounds, drawn: now, told: false, shown: shown.clone() });
        Ok((shown, gone))
    }

    /// The sentences about the strokes on these surfaces, each with the ids of the strokes it tells of.
    fn sentences(kept: &Kept, stage: &Stage, view: &[String]) -> Vec<(String, Vec<String>)> {
        let mut all = Vec::new();
        for id in view {
            let marks: Vec<&Mark> = kept.marks.iter().filter(|mark| !mark.told && mark.surface == *id).collect();
            if marks.is_empty() {
                continue;
            }
            let on = stage.surface(id);
            let name = |name: &Name| match on.and_then(|surface| surface.thing(&name.thing)) {
                None => "something that is gone".to_owned(),
                Some(thing) => match &name.part {
                    Some(part) => format!("\"{part}\" in #{} `{}`", thing.n, thing.id),
                    None => format!("#{} `{}`", thing.n, thing.id),
                },
            };
            let mut lines =
                vec![format!("The person drew on `{id}` with the laser pointer, oldest first (in surface units):")];
            for (n, mark) in marks.iter().enumerate() {
                let (shape, did) = words(&mark.reading, &name, true);
                let place = match mark.bounds {
                    Some(Rect { x, y, w, h }) => format!(" Bounds x {x:.0}, y {y:.0}, w {w:.0}, h {h:.0}."),
                    None => " This is a scene in space, as the person sees it.".to_owned(),
                };
                lines.push(format!("{}. {}: {shape} {did}.{place}", n + 1, mark.colour));
            }
            all.push((lines.join("\n"), marks.iter().map(|mark| mark.id.clone()).collect()));
        }
        all
    }

    /// What the assistant has to hear about the strokes on these surfaces, once, and which strokes that were. Things
    /// have the numbers and names they have now: the person drew on what they saw, and it may have changed since.
    fn news(&self, stage: &Stage, view: &[String], now: Instant) -> (Vec<String>, Vec<String>) {
        let mut kept = self.kept();
        kept.fresh(now);
        let (lines, told): (Vec<String>, Vec<Vec<String>>) = Self::sentences(&kept, stage, view).into_iter().unzip();
        let told = told.concat();
        for mark in &mut kept.marks {
            mark.told |= told.contains(&mark.id);
        }
        (lines, told)
    }

    /// The same for whoever asks, which tells the assistant nothing.
    pub fn look(&self, stage: &Stage, view: &[String]) -> String {
        let mut kept = self.kept();
        kept.fresh(Instant::now());
        Self::sentences(&kept, stage, view).into_iter().map(|(words, _)| format!("\n{words}")).collect()
    }

    /// Whether there is a stroke on these surfaces that the assistant has not been told of.
    pub fn waiting(&self, view: &[String]) -> bool {
        let mut kept = self.kept();
        kept.fresh(Instant::now());
        kept.marks.iter().any(|mark| !mark.told && view.contains(&mark.surface))
    }

    /// For an assistant that may have missed what it was told: the strokes that are young enough wait again. Returns
    /// what the pages have to hear to show them again.
    pub fn forget(&self) -> Vec<Value> {
        self.forget_at(Instant::now())
    }

    fn forget_at(&self, now: Instant) -> Vec<Value> {
        let mut kept = self.kept();
        kept.fresh(now);
        let again = kept.marks.iter_mut().filter(|mark| mark.told).map(|mark| {
            mark.told = false;
            let mut shown = mark.shown.clone();
            shown["again"] = json!(true);
            shown
        });
        again.collect()
    }

    /// Takes every stroke back. Returns the ones that were waiting.
    fn wipe(&self) -> Vec<String> {
        let mut kept = self.kept();
        kept.last = None;
        kept.marks.drain(..).filter(|mark| !mark.told).map(|mark| mark.id).collect()
    }

    /// The outline of the stroke that was drawn last, as long as its surface is there. It stays after the stroke has
    /// faded and after the assistant heard of it, until the next stroke or until all are taken back.
    #[allow(dead_code, reason = "for the lane that cuts a picture along a stroke")]
    pub fn last(&self, stage: &Stage) -> Option<Outline> {
        self.kept().last.clone().filter(|outline| stage.surface(&outline.surface).is_some())
    }
}

fn capital(word: &str) -> String {
    let mut letters = word.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// Tells every page that these strokes are over: told, taken back, or pushed out by another one.
fn over(hub: &Hub, gone: Vec<String>, wiped: bool) {
    if !gone.is_empty() || wiped {
        hub.tell(json!({"type": "laser", "gone": gone, "wiped": wiped}));
    }
}

/// Takes every stroke back, for a page or for a word. It happens here, once, and the pages hear what is gone.
pub fn wipe(hub: &Hub) {
    over(hub, hub.marks.wipe(), true);
}

/// A page drew a stroke, or takes all of them back. A stroke is read against what the person sees, which includes
/// what the assistant is still writing.
pub fn hear(hub: &Hub, sent: Sent) -> Result<(), String> {
    if sent.wipe {
        wipe(hub);
        return Ok(());
    }
    let id = sent.id.clone();
    match hub.marks.keep(&hub.picture(), sent, Instant::now()) {
        Ok((shown, gone)) => {
            over(hub, gone, false);
            hub.tell(shown);
            Ok(())
        }
        Err(why) => {
            // The page that drew it shows it already. Nobody is going to hear of it, so it must not go on glowing.
            if !id.is_empty() && id.len() <= 40 {
                over(hub, vec![id], false);
            }
            Err(why)
        }
    }
}

/// What the assistant is told about the strokes on these surfaces, along with the next words. The pages hear that it
/// has them now, so what still glows is what it has not been told.
pub fn tell(hub: &Hub, stage: &Stage, view: &[String]) -> Vec<String> {
    let (lines, told) = hub.marks.news(stage, view, Instant::now());
    over(hub, told, false);
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stage::tests::stage;

    fn target(thing: &str, part: Option<&str>, rect: [f32; 4]) -> Target {
        let name = Name { thing: thing.into(), part: part.map(str::to_owned) };
        Target { name, rect: Rect::new(rect[0], rect[1], rect[2], rect[3]) }
    }

    fn named(thing: &str) -> Name {
        Name { thing: thing.into(), part: None }
    }

    /// Three cards in a row: `a` around [0, 0], `b` around [300, 0] and `c` around [600, 0], each 160 by 80.
    fn cards() -> Vec<Target> {
        ["a", "b", "c"]
            .iter()
            .enumerate()
            .map(|(i, id)| target(id, None, [i as f32 * 300.0 - 80.0, -40.0, 160.0, 80.0]))
            .collect()
    }

    /// A loop by an unsteady hand: an ellipse of twelve points that wobbles and stops a fifth short of where it began.
    fn rough([cx, cy]: [f32; 2], [rx, ry]: [f32; 2]) -> Vec<[f32; 2]> {
        (0..12)
            .map(|i| {
                let angle = i as f32 / 11.0 * 0.8 * std::f32::consts::TAU + 0.3;
                let wobble = 1.0 + 0.08 * (i as f32 * 2.3).sin();
                [cx + rx * wobble * angle.cos(), cy + ry * wobble * angle.sin()]
            })
            .collect()
    }

    /// A line of ten points that shakes a little.
    fn line(from: [f32; 2], to: [f32; 2]) -> Vec<[f32; 2]> {
        (0..10)
            .map(|i| {
                let t = i as f32 / 9.0;
                [from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t + 3.0 * (i as f32 * 1.7).sin()]
            })
            .collect()
    }

    #[test]
    fn a_rough_loop_is_around_the_things_that_are_mostly_inside_it() {
        // Around the first two cards, cutting a corner of the third.
        let around = rough([150.0, 0.0], [330.0, 120.0]);
        assert_eq!(read(&around, 1.0, &cards()), Reading::Around(vec![named("a"), named("b")]));
        // However far in or out the person was: the same loop on the surface reads the same.
        for zoom in [0.4, 3.0] {
            assert_eq!(read(&around, zoom, &cards()), Reading::Around(vec![named("a"), named("b")]), "{zoom}");
        }
    }

    #[test]
    fn a_loop_around_nothing_is_a_region_and_one_inside_a_thing_a_spot() {
        let region = Reading::Region { near: vec![named("b")] };
        assert_eq!(read(&rough([300.0, 160.0], [90.0, 60.0]), 1.0, &cards()), region);
        assert_eq!(read(&rough([300.0, 900.0], [90.0, 60.0]), 1.0, &cards()), Reading::Region { near: vec![] });
        let large = [target("g", None, [-400.0, -300.0, 800.0, 600.0])];
        assert_eq!(read(&rough([100.0, 50.0], [60.0, 40.0]), 1.0, &large), Reading::Spot(named("g")));
    }

    /// An ellipse that wobbles, drawn round this many times.
    fn round(times: f32, [cx, cy]: [f32; 2], [rx, ry]: [f32; 2]) -> Vec<[f32; 2]> {
        (0..40)
            .map(|i| {
                let angle = i as f32 / 39.0 * times * std::f32::consts::TAU + 0.3;
                let wobble = 1.0 + 0.06 * (i as f32 * 1.3).sin();
                [cx + rx * wobble * angle.cos(), cy + ry * wobble * angle.sin()]
            })
            .collect()
    }

    #[test]
    fn a_loop_drawn_round_more_than_once_is_still_around_what_is_inside_it() {
        // Twice for emphasis, or an overshoot that stops on the far side: the second card is inside all the same.
        for times in [1.0, 1.25, 1.5, 1.75, 2.0, 2.2] {
            let around = round(times, [300.0, 0.0], [130.0, 90.0]);
            assert_eq!(read(&around, 1.0, &cards()), Reading::Around(vec![named("b")]), "{times}");
        }
    }

    #[test]
    fn a_loop_is_one_wherever_it_is_and_a_line_there_and_back_is_none() {
        let far = [target("f", None, [500_020.0, 500_020.0, 60.0, 60.0])];
        let square = [[5e5, 5e5], [500_100.0, 5e5], [500_100.0, 500_100.0], [5e5, 500_100.0], [5e5, 500_010.0]];
        assert_eq!(read(&square, 1.0, &far), Reading::Around(vec![named("f")]));
        // Exactly level, out and back: it has no area at all, and neither has the thing it misses.
        let flat = [[0.0, 300.0], [100.0, 300.0], [0.0, 300.0]];
        let thin = [target("t", None, [50.0, 900.0, 0.0, 40.0])];
        let Reading::Stroke { through, .. } = read(&flat, 1.0, &thin) else { panic!("a loop") };
        assert_eq!(through, vec![]);
        // Neither is it passed through by a line that runs exactly along it.
        let down = [[50.0, 600.0], [50.0, 950.0], [50.0, 1300.0]];
        let Reading::Stroke { through, .. } = read(&down, 1.0, &thin) else { panic!("a loop") };
        assert_eq!(through, vec![]);
    }

    #[test]
    fn a_scribble_comes_back_to_where_it_began_and_is_no_loop() {
        // There and back again along the same way: it encloses nothing.
        let mut scribble = line([0.0, 100.0], [600.0, 110.0]);
        scribble.extend(line([600.0, 112.0], [20.0, 104.0]));
        assert!(matches!(read(&scribble, 1.0, &cards()), Reading::Stroke { .. }));
    }

    #[test]
    fn a_small_mark_is_a_point_at_what_is_near_it() {
        let dot = [[70.0, 44.0], [72.0, 47.0], [71.0, 49.0]];
        // Just below the first card, and still meant.
        assert_eq!(read(&dot, 1.0, &cards()), Reading::Point(End::At(named("a"))));
        let nowhere = [[150.0, 300.0], [152.0, 303.0]];
        assert_eq!(read(&nowhere, 1.0, &cards()), Reading::Point(End::Place([151.0, 301.5])));
        // Zoomed far in, the same few units are a line across the screen.
        assert!(matches!(read(&dot, 20.0, &cards()), Reading::Stroke { .. }));
    }

    #[test]
    fn an_open_stroke_says_where_it_begins_and_ends_and_what_it_passes() {
        let all = read(&line([0.0, 0.0], [600.0, 10.0]), 1.0, &cards());
        let ends = |from: End, to: End, through: &[&str]| Reading::Stroke {
            from,
            to,
            through: through.iter().map(|id| named(id)).collect(),
            under: None,
        };
        assert_eq!(all, ends(End::At(named("a")), End::At(named("c")), &["b"]));
        // Into empty space: the end is a place, and the way it was drawn is kept.
        let out = read(&line([300.0, 0.0], [300.0, 400.0]), 1.0, &cards());
        assert_eq!(out, ends(End::At(named("b")), End::Place([300.0, 400.0 + 3.0 * (9.0f32 * 1.7).sin()]), &[]));
        // Past a card without touching much of it.
        let past = read(&line([-200.0, 300.0], [-200.0, -300.0]), 1.0, &cards());
        assert!(
            matches!(past, Reading::Stroke { from: End::Place(_), to: End::Place(_), ref through, .. } if through.is_empty())
        );
    }

    #[test]
    fn a_level_stroke_below_a_thing_runs_along_its_bottom_edge() {
        let below = read(&line([230.0, 52.0], [370.0, 55.0]), 1.0, &cards());
        let Reading::Stroke { under, through, .. } = &below else { panic!("{below:?}") };
        assert_eq!((under, through.len()), (&Some(named("b")), 0));
        let number = |name: &Name| format!("#{}", name.thing);
        assert_eq!(words(&below, &number, false).1, "along the bottom edge of #b");
        // A slanted one does not.
        let slanted = read(&line([230.0, 52.0], [370.0, 150.0]), 1.0, &cards());
        assert!(matches!(slanted, Reading::Stroke { under: None, .. }), "{slanted:?}");
    }

    #[test]
    fn a_part_is_meant_until_its_thing_is() {
        // A chart with two bars, as wide as both.
        let chart = [
            target("d", None, [0.0, 0.0, 400.0, 300.0]),
            target("d", Some("Rent"), [40.0, 100.0, 80.0, 200.0]),
            target("d", Some("Food"), [200.0, 180.0, 80.0, 120.0]),
        ];
        let rent = Name { thing: "d".into(), part: Some("Rent".into()) };
        assert_eq!(read(&rough([80.0, 200.0], [70.0, 130.0]), 1.0, &chart), Reading::Around(vec![rent.clone()]));
        assert_eq!(read(&[[80.0, 200.0]], 1.0, &chart), Reading::Point(End::At(rent)));
        assert_eq!(read(&rough([200.0, 150.0], [320.0, 240.0]), 1.0, &chart), Reading::Around(vec![named("d")]));
    }

    fn board() -> Stage {
        stage(json!([
            {"op": "open", "surface": "s", "module": "board", "title": "Sign-up"},
            {"kind": "card", "id": "form", "title": "Form", "at": [0, 0]},
            {"kind": "card", "id": "mail", "title": "Confirm", "at": [400, 0]},
            {"kind": "card", "id": "db", "title": "Store", "at": [800, 0]},
            {"kind": "link", "id": "l", "from": "form", "to": "db"},
        ]))
    }

    fn sent(id: &str, color: &str, points: Vec<[f32; 2]>) -> Sent {
        Sent { id: id.into(), surface: "s".into(), color: color.into(), zoom: Some(1.0), points, ..Sent::default() }
    }

    fn view() -> Vec<String> {
        vec!["s".to_owned()]
    }

    #[test]
    fn the_assistant_is_told_once_what_each_stroke_did_in_the_words_of_the_canvas() {
        let (marks, stage, now) = (Marks::default(), board(), Instant::now());
        let (shown, gone) = marks.keep(&stage, sent("1", "leaf", rough([200.0, 0.0], [380.0, 130.0])), now).unwrap();
        assert_eq!(
            (shown["reads"].as_str(), shown["closed"].as_bool(), gone.len()),
            (Some("Green: around #1 and #2"), Some(true), 0)
        );
        let (shown, _) = marks.keep(&stage, sent("2", "rose", line([0.0, 0.0], [600.0, 300.0])), now).unwrap();
        assert_eq!(shown["reads"], "Pink: from #1 to an empty place");
        marks.keep(&stage, sent("3", "amber", rough([800.0, 170.0], [100.0, 70.0])), now).unwrap();
        // A link is never what a stroke means: it is in view as far as its ends are.
        let (lines, told) = marks.news(&stage, &view(), now + Duration::from_secs(5));
        let [line] = &lines[..] else { panic!("{lines:?}") };
        let mut told_lines = line.lines();
        assert_eq!(
            told_lines.next(),
            Some("The person drew on `s` with the laser pointer, oldest first (in surface units):")
        );
        let green = told_lines.next().unwrap();
        assert!(green.starts_with("1. green: a loop around #1 `form` and #2 `mail`. Bounds x "), "{green}");
        let pink = told_lines.next().unwrap();
        assert!(pink.starts_with("2. pink: a stroke from #1 `form` to an empty place at (600, 30"), "{pink}");
        let yellow = told_lines.next().unwrap();
        assert!(yellow.starts_with("3. yellow: a loop around an empty region near #3 `db`. Bounds x "), "{yellow}");
        assert_eq!(told, ["1", "2", "3"]);
        // It has them now.
        assert_eq!(marks.news(&stage, &view(), now + Duration::from_secs(6)), (vec![], vec![]));
        assert!(!marks.waiting(&view()));
    }

    #[test]
    fn strokes_wait_a_minute_after_the_last_one_and_come_back_for_an_assistant_that_missed_them() {
        let (marks, stage, now) = (Marks::default(), board(), Instant::now());
        let after = |seconds| now + Duration::from_secs(seconds);
        marks.keep(&stage, sent("1", "leaf", rough([200.0, 0.0], [380.0, 130.0])), now).unwrap();
        // A second one keeps the first alive: they are one drawing.
        marks.keep(&stage, sent("2", "rose", vec![[400.0, 0.0]]), after(50)).unwrap();
        let (lines, told) = marks.news(&stage, &view(), after(100));
        assert!(lines[0].contains("1. green") && lines[0].contains("2. pink: a point at #2 `mail`."), "{lines:?}");
        assert_eq!(told.len(), 2);
        // Its words were stopped: both wait again, and the pages show them again.
        let again = marks.forget_at(after(105));
        assert_eq!(again.iter().map(|shown| (&shown["stroke"]["id"], &shown["again"])).collect::<Vec<_>>().len(), 2);
        assert_eq!(again[0]["again"], true);
        assert_eq!(marks.news(&stage, &view(), after(106)).1.len(), 2);
        // Later nobody sees them any more, so they are not told either.
        assert!(marks.forget_at(after(111)).is_empty());
        marks.keep(&stage, sent("3", "amber", vec![[0.0, 0.0]]), after(200)).unwrap();
        assert_eq!(marks.news(&stage, &view(), after(261)), (vec![], vec![]));
    }

    #[test]
    fn a_colour_means_one_stroke_and_another_surface_waits_for_words_about_it() {
        let (marks, mut stage, now) = (Marks::default(), board(), Instant::now());
        marks.keep(&stage, sent("1", "leaf", vec![[0.0, 0.0]]), now).unwrap();
        let (_, gone) = marks.keep(&stage, sent("2", "leaf", vec![[400.0, 0.0]]), now).unwrap();
        assert_eq!(gone, ["1"]);
        // The person talks about something else that they have in view.
        assert_eq!(marks.news(&stage, &["other".to_owned()], now), (vec![], vec![]));
        assert!(marks.waiting(&view()));
        // The thing was deleted before they spoke.
        stage = stage.apply(&[json!({"op": "remove", "surface": "s", "id": "mail"})]).unwrap().stage;
        let (lines, _) = marks.news(&stage, &view(), now);
        assert!(
            lines[0].ends_with("1. green: a point at something that is gone. Bounds x 400, y 0, w 0, h 0."),
            "{lines:?}"
        );
    }

    #[test]
    fn the_last_outline_outlives_its_stroke_and_nothing_else_is_accepted() {
        let (marks, stage, now) = (Marks::default(), board(), Instant::now());
        assert_eq!(marks.last(&stage), None);
        marks
            .keep(
                &stage,
                sent("1", "leaf", vec![[0.0, 0.0], [300.0, 0.0], [300.0, 200.0], [0.0, 200.0], [0.0, 20.0]]),
                now,
            )
            .unwrap();
        marks.news(&stage, &view(), now);
        let outline = Outline { surface: "s".into(), bounds: Rect::new(0.0, 0.0, 300.0, 200.0), closed: true };
        assert_eq!(marks.last(&stage), Some(outline));
        assert_eq!(marks.last(&Stage::default()), None);
        assert!(marks.wipe().is_empty());
        assert_eq!(marks.last(&stage), None);
        // What is no stroke of the pointer is refused.
        for wrong in [
            sent("1", "black", vec![[0.0, 0.0]]),
            sent("", "leaf", vec![[0.0, 0.0]]),
            sent("1", "leaf", vec![]),
            sent("1", "leaf", vec![[f32::NAN, 0.0]]),
            sent("1", "leaf", vec![[0.0, 0.0]; 65]),
            Sent { surface: "nowhere".into(), ..sent("1", "leaf", vec![[0.0, 0.0]]) },
            Sent { zoom: None, ..sent("1", "leaf", vec![[0.0, 0.0]]) },
        ] {
            assert!(marks.keep(&stage, wrong.clone(), now).is_err(), "{wrong:?}");
        }
    }
}
