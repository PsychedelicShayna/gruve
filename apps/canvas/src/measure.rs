//! Exact places for the assistant: where each thing of a surface is drawn, which things lie on top of each other or
//! stand too close, and what of it the person has on the screen.
//!
//! Everything here comes from the layout the server computes, so it needs no page. The words are those of
//! `viewport.rs`: surface units, frame, zoom, size, and in full, in part, not in view.

use crate::embed;
use crate::geometry;
use crate::scene::Rect;
use crate::stage::{Stage, Surface};
use crate::viewport::{self, Report, Within};

/// Things that keep at least this much room between them are not worth a word. The board keeps a little more by
/// itself, so one that it arranged reports nothing.
pub const GAP: f32 = 20.0;
/// Modules that put their things in place themselves, so that `at` only says where in the order a thing comes. Nothing
/// can be moved clear of its neighbour there, so no pairs are named.
const ARRANGED: &[&str] = &["kanban"];
/// The most pairs that are named. The rest is counted.
const PAIRS: usize = 30;
/// Around the things a picture was asked of, so that what stands beside them is seen as well.
const AROUND: f32 = 40.0;
/// Around a whole surface.
const MARGIN: f32 = 24.0;
/// No side of a picture for the assistant is longer than this many pixels, or shorter than `SMALLEST`.
pub const LARGEST: u32 = 1280;
const SMALLEST: u32 = 16;
/// The narrowest picture that can be asked for.
pub const NARROWEST: u32 = 256;

/// One thing of a surface, as it is drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub n: u32,
    pub id: String,
    pub kind: String,
    /// Its centre, if it has a place of its own: what `{"op":"set","id":…,"at":[x,y]}` sets.
    pub at: Option<[f32; 2]>,
    /// The box around everything it draws. `None` in a scene in space, and for what draws nothing.
    pub bounds: Option<Rect>,
    /// A person can drag it, so the assistant can place it. Only such things are compared with each other.
    pub movable: bool,
    /// How much of it the person has on the screen, if a page has said what it shows.
    pub view: Option<Within>,
}

/// Two movable things and how they stand to each other.
#[derive(Clone, Debug, PartialEq)]
pub struct Pair {
    pub a: u32,
    pub b: u32,
    /// The size of what they share. Nothing if they only stand close.
    pub overlap: [f32; 2],
    /// The room between them, for a pair that does not overlap.
    pub apart: f32,
    /// How far one of them has to go along x, or along y, until `gap` lies between them.
    pub clear: [f32; 2],
    /// The nearest place for one of the two, by its number and its new `at`, where it is `gap` clear of everything
    /// that can be moved, as things stand now. `None` if a single straight move of one of them finds no such place, and
    /// for a pair beyond the `PAIRS` that are named.
    pub free: Option<(u32, [f32; 2])>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Facts {
    pub head: String,
    /// The box around everything that is drawn, with what the module wants in view.
    pub bounds: Rect,
    /// What the page whose view counts shows of the surface.
    pub report: Option<Report>,
    /// The scene is in three dimensions, so nothing has a flat place.
    pub space: bool,
    pub things: Vec<Seen>,
    /// The module places the things itself, so nothing is said about overlaps or room.
    pub arranged: bool,
    pub gap: f32,
    pub overlaps: Vec<Pair>,
    pub close: Vec<Pair>,
}

/// Measures a surface as it is settled. `chosen` are ids or numbers (`#3`): with any, only those are listed, and only
/// pairs with at least one of them. `gap` is the room below which two things count as close.
pub fn measure(
    stage: &Stage,
    surface: &Surface,
    chosen: &[String],
    gap: f32,
    report: Option<Report>,
) -> Result<Facts, String> {
    if !(gap.is_finite() && (0.0..=10_000.0).contains(&gap)) {
        return Err("`gap` is a number of surface units from 0 up.".into());
    }
    let chosen: Vec<String> = chosen.iter().map(|name| surface.resolve(name)).collect::<Result<_, _>>()?;
    let scene = embed::scene(stage, surface);
    let space = scene.space.is_some();
    let drawn = if space { vec![] } else { geometry::of_things(&scene) };
    let bounds_of = |id: &str| drawn.iter().find(|(other, _)| *other == id).map(|(_, rect)| *rect);
    let movable = |id: &str| scene.nodes.iter().any(|node| node.drag && node.thing.as_deref() == Some(id));
    let all: Vec<Seen> = surface
        .things
        .iter()
        .map(|thing| {
            let bounds = bounds_of(&thing.id);
            let view = report.as_ref().zip(bounds.as_ref()).and_then(|(report, rect)| viewport::within(rect, report));
            let (n, id, kind) = (thing.n, thing.id.clone(), thing.kind.clone());
            Seen { n, id, kind, at: thing.pos, bounds, movable: movable(&thing.id), view }
        })
        .collect();
    let is_chosen = |seen: &Seen| chosen.is_empty() || chosen.contains(&seen.id);
    let (mut overlaps, mut close) = (Vec::new(), Vec::new());
    let arranged = ARRANGED.contains(&surface.module.as_str());
    let free_to_go = |s: &&Seen| s.movable && !arranged;
    let placed: Vec<(&Seen, Rect)> = all.iter().filter(free_to_go).filter_map(|s| Some((s, s.bounds?))).collect();
    // A part lies on its whole on purpose (`on`, as in a sketch), directly or through other parts. Most surfaces have
    // no such thing, and then nothing is looked up.
    let nested = surface.things.iter().any(|thing| !thing.text("on").is_empty());
    let part = |part: &Seen, whole: &Seen| {
        let mut at = surface.thing(&part.id);
        for _ in 0..surface.things.len() {
            at = at.and_then(|thing| surface.thing(thing.text("on")));
            match at {
                Some(thing) if thing.id == whole.id => return true,
                Some(_) => {}
                None => break,
            }
        }
        false
    };
    let joined = |one: &Seen, other: &Seen| nested && (part(one, other) || part(other, one));
    for (i, (one, a)) in placed.iter().enumerate() {
        for (j, (other, b)) in placed.iter().enumerate().skip(i + 1) {
            // The boxes first: that is cheap, and most pairs have nothing to do with each other.
            if !(is_chosen(one) || is_chosen(other)) || !a.grow(gap).overlaps(b) || joined(one, other) {
                continue;
            }
            // How far they reach into each other along each axis. Below zero, that much room is between them.
            let into = [a.right().min(b.right()) - a.x.max(b.x), a.bottom().min(b.bottom()) - a.y.max(b.y)];
            // The shorter of the two ways apart along an axis: one of them goes left or right, up or down.
            let clear = [(a.right() - b.x).min(b.right() - a.x) + gap, (a.bottom() - b.y).min(b.bottom() - a.y) + gap];
            let pair = Pair { a: one.n, b: other.n, overlap: [0.0; 2], apart: 0.0, clear, free: None };
            if into[0] > 0.0 && into[1] > 0.0 {
                overlaps.push((Pair { overlap: into, ..pair }, i, j));
            } else {
                close.push((Pair { apart: (-into[0]).max(-into[1]).max(0.0), ..pair }, i, j));
            }
        }
    }
    let area = |pair: &Pair| pair.overlap[0] * pair.overlap[1];
    overlaps.sort_by(|one, other| area(&other.0).total_cmp(&area(&one.0)));
    close.sort_by(|one, other| one.0.apart.total_cmp(&other.0.apart));
    // A free place is looked for only for the pairs that are named: each search goes through everything that is placed.
    let with_places = |pairs: Vec<(Pair, usize, usize)>| -> Vec<Pair> {
        let place = |(at, (pair, i, j)): (usize, (Pair, usize, usize))| {
            let ((one, a), (other, b)) = (&placed[i], &placed[j]);
            let free = if at < PAIRS { free((one, a), (other, b), gap, &placed, &joined) } else { None };
            Pair { free, ..pair }
        };
        pairs.into_iter().enumerate().map(place).collect()
    };
    let (overlaps, close) = (with_places(overlaps), with_places(close));
    let things: Vec<Seen> = all.into_iter().filter(|seen| chosen.is_empty() || chosen.contains(&seen.id)).collect();
    let bounds = whole(&scene.bounds, drawn.iter().map(|(_, rect)| *rect));
    Ok(Facts { head: surface.describe_head(), bounds, report, space, things, arranged, gap, overlaps, close })
}

/// The nearest place for one of two things that is `gap` clear of every movable thing: one of them goes straight left,
/// right, up or down past the other. The second of the two is moved if that is no further. The way is a unit longer
/// than it has to be, and the place is tried as it is said, in whole units, so that it is still clear there. What is
/// `joined` to the thing that goes, as a part or as its whole, is not in its way.
fn free(
    one: (&Seen, &Rect),
    other: (&Seen, &Rect),
    gap: f32,
    placed: &[(&Seen, Rect)],
    joined: &dyn Fn(&Seen, &Seen) -> bool,
) -> Option<(u32, [f32; 2])> {
    let mut ways: Vec<(f32, u32, [f32; 2])> = Vec::new();
    for ((moved, rect), (_, stays)) in [(other, one), (one, other)] {
        let Some([x, y]) = moved.at else { continue };
        let steps = [
            [stays.right() + gap - rect.x, 0.0],
            [-(rect.right() - stays.x + gap), 0.0],
            [0.0, stays.bottom() + gap - rect.y],
            [0.0, -(rect.bottom() - stays.y + gap)],
        ];
        for step in steps {
            let [dx, dy] = step.map(|d: f32| if d == 0.0 { 0.0 } else { d.signum() * (d.abs().ceil() + 1.0) });
            // Where it really comes to lie: the place is said rounded, also along the axis it does not go.
            let (far, at) = (dx.abs() + dy.abs(), [(x + dx).round(), (y + dy).round()]);
            let there = Rect::new(rect.x + at[0] - x, rect.y + at[1] - y, rect.w, rect.h).grow(gap);
            let beside = |thing: &Seen| thing.n == moved.n || joined(thing, moved);
            if placed.iter().all(|(thing, taken)| !there.overlaps(taken) || beside(thing)) {
                ways.push((far, moved.n, at));
            }
        }
    }
    // The first of the shortest, and those of the second thing come first.
    ways.into_iter().reduce(|best, way| if way.0 < best.0 { way } else { best }).map(|(_, n, at)| (n, at))
}

/// The box around what a module wants in view and everything that is drawn.
fn whole(wanted: &Rect, drawn: impl Iterator<Item = Rect>) -> Rect {
    let wanted = (wanted.w > 0.0 && wanted.h > 0.0).then_some(*wanted);
    Rect::around(wanted.into_iter().chain(drawn)).unwrap_or_default()
}

fn list(rect: &Rect) -> String {
    format!("[{:.0},{:.0},{:.0},{:.0}]", rect.x, rect.y, rect.w, rect.h)
}

impl Facts {
    /// The answer for the assistant, in lines like those of `Stage::describe`.
    pub fn words(&self) -> String {
        let mut text = format!("{}.", self.head);
        if self.space {
            text += " This surface is in space, so its things have no flat place. Ask for a picture of it.";
            if let Some(camera) = self.report.as_ref().and_then(|report| report.camera) {
                let [x, y, z] = camera.target;
                text += &format!(
                    "\nView: camera at yaw {:.2}, pitch {:.2}, {:.1} from [{x:.1},{y:.1},{z:.1}].",
                    camera.yaw, camera.pitch, camera.far
                );
            }
        } else {
            text += " Surface units, x right, y down. `at` is the centre of a thing and is what {\"op\":\"set\",\"id\":…,\"at\":[x,y]} sets. `bounds` is [left,top,width,height] of what is drawn.";
            text += &format!("\nEverything drawn: {}.", list(&self.bounds));
            text += &match &self.report {
                None => "\nView: unknown, no window has said what it shows.".to_owned(),
                Some(Report { fitted: true, size, .. }) => {
                    format!("\nView: fitted, so the person sees everything, on {:.0}x{:.0} pixels.", size.w, size.h)
                }
                Some(Report { frame: Some(frame), zoom, size, .. }) => format!(
                    "\nView: frame {}, zoom {:.2}, size {:.0}x{:.0} pixels.",
                    list(&Rect::new(frame.x, frame.y, frame.w, frame.h)),
                    zoom.unwrap_or(1.0),
                    size.w,
                    size.h
                ),
                Some(_) => String::new(),
            };
        }
        for seen in &self.things {
            text += &format!("\n#{} {} {}", seen.n, seen.id, seen.kind);
            if let Some([x, y]) = seen.at {
                text += &format!(" at:[{x:.0},{y:.0}]");
            }
            if let Some(bounds) = &seen.bounds {
                text += &format!(" bounds:{}", list(bounds));
            }
            if let Some(view) = seen.view {
                text += &format!(" {}", view.words());
            }
        }
        let named = |pairs: &[Pair], one: &dyn Fn(&Pair) -> String| {
            let mut parts: Vec<String> = pairs.iter().take(PAIRS).map(one).collect();
            if pairs.len() > PAIRS {
                parts.push(format!("and {} more", pairs.len() - PAIRS));
            }
            parts.join(". ")
        };
        let clear = |pair: &Pair| {
            let [x, y] = pair.clear.map(f32::ceil);
            let free = match pair.free {
                Some((n, [x, y])) => format!("free: #{n} at:[{x:.0},{y:.0}]"),
                None => "no free place one straight move away".to_owned(),
            };
            format!("clear after {x:.0} along x or {y:.0} along y, {free}")
        };
        if !self.overlaps.is_empty() {
            let one = |pair: &Pair| {
                let [w, h] = pair.overlap;
                format!("#{} and #{} by {w:.0}x{h:.0}, {}", pair.a, pair.b, clear(pair))
            };
            text += &format!("\nOverlaps: {}.", named(&self.overlaps, &one));
        }
        if !self.close.is_empty() {
            let one = |pair: &Pair| format!("#{} and #{}, {:.0} apart, {}", pair.a, pair.b, pair.apart, clear(pair));
            text += &format!("\nCloser than {:.0}: {}.", self.gap, named(&self.close, &one));
        }
        if self.arranged {
            text += "\nThis surface puts its things in place itself: `at` only says where in the order a thing comes, so nothing is named as overlapping or too close.";
        } else if !self.space && self.overlaps.is_empty() && self.close.is_empty() {
            text += &format!("\nNothing that can be moved overlaps or stands closer than {:.0}.", self.gap);
        } else if !self.space {
            text += "\nA `free` place is clear of everything that can be moved, as it stands now. Move one thing there, then measure again.";
        }
        text
    }
}

/// What a picture is to show.
#[derive(Clone, Debug, PartialEq)]
pub enum Region {
    /// The whole surface.
    All,
    /// These things, by id or number, with what stands around them.
    Things(Vec<String>),
    /// This rectangle of the surface.
    Rect(Rect),
    /// What the person has on the screen.
    View,
}

/// The rectangle of a surface that a picture of this region shows, in surface units. `None` for a scene in space, which
/// has no flat surface and is always pictured whole.
pub fn region(stage: &Stage, surface: &Surface, of: &Region, report: Option<&Report>) -> Result<Option<Rect>, String> {
    let scene = embed::scene(stage, surface);
    if scene.space.is_some() {
        return match of {
            Region::All => Ok(None),
            _ => {
                Err("This surface is in space and has no flat part to cut out. Ask for a picture of all of it.".into())
            }
        };
    }
    let drawn = geometry::of_things(&scene);
    let all = || whole(&scene.bounds, drawn.iter().map(|(_, rect)| *rect)).grow(MARGIN);
    let rect = match of {
        Region::All => all(),
        Region::Things(names) => {
            let ids: Vec<String> = names.iter().map(|name| surface.resolve(name)).collect::<Result<_, _>>()?;
            let boxes = drawn.iter().filter(|(id, _)| ids.iter().any(|chosen| chosen == id)).map(|(_, rect)| *rect);
            Rect::around(boxes).ok_or("None of these things draws anything.")?.grow(AROUND)
        }
        Region::Rect(rect) => *rect,
        Region::View => match report {
            None => return Err("No window has said what it shows, so the view is not known.".into()),
            // A view that fits itself shows everything, wherever its frame was when it reported.
            Some(Report { fitted: true, .. }) => all(),
            Some(Report { frame: Some(frame), .. }) => Rect::new(frame.x, frame.y, frame.w, frame.h),
            Some(_) => return Err("The view of this surface has no frame.".into()),
        },
    };
    let sides = [rect.x, rect.y, rect.w, rect.h];
    if !sides.iter().all(|side| side.is_finite() && side.abs() < 1e7) || rect.w < 1.0 || rect.h < 1.0 {
        return Err("A region is [x, y, width, height] in surface units, at least one unit wide and high.".into());
    }
    Ok(Some(rect))
}

/// The size of a picture of a region in pixels: as wide as asked if the limits allow, and as high as its shape needs.
/// Without a region it is 16 to 9, as a scene in space is drawn.
pub fn pixels(region: Option<&Rect>, width: u32) -> [u32; 2] {
    let wide = width.clamp(NARROWEST, LARGEST) as f32;
    let shape = region.map_or(9.0 / 16.0, |rect| rect.h / rect.w);
    // A tall region is as high as allowed, and narrower for it.
    let wide = if wide * shape > LARGEST as f32 { LARGEST as f32 / shape } else { wide };
    let side = |pixels: f32| (pixels.round() as u32).clamp(SMALLEST, LARGEST);
    [side(wide), side(wide * shape)]
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::stage::tests::stage;

    fn board(things: Value) -> Stage {
        let mut edits = vec![json!({"op": "open", "surface": "s", "module": "board", "title": "Sign-up"})];
        edits.extend(things.as_array().unwrap().iter().cloned());
        stage(Value::Array(edits))
    }

    fn facts(stage: &Stage, chosen: &[&str], gap: f32, report: Option<Report>) -> Result<Facts, String> {
        let chosen: Vec<String> = chosen.iter().map(|name| (*name).to_owned()).collect();
        measure(stage, stage.current().unwrap(), &chosen, gap, report)
    }

    fn looks_at(frame: [f32; 4], fitted: bool) -> Report {
        let [x, y, w, h] = frame;
        let report = json!({
            "surface": "s", "zoom": 1, "size": {"w": w, "h": h}, "fitted": fitted,
            "frame": {"x": x, "y": y, "w": w, "h": h},
        });
        serde_json::from_value(report).unwrap()
    }

    #[test]
    fn two_cards_on_one_spot_overlap_until_one_has_gone_as_far_as_it_says() {
        let cards = |x: f32| {
            board(json!([
                {"kind": "card", "id": "a", "title": "Form", "at": [0, 0]},
                {"kind": "card", "id": "b", "title": "Form", "at": [x, 0]},
            ]))
        };
        let found = facts(&cards(30.0), &[], GAP, None).unwrap();
        let [pair] = &found.overlaps[..] else { panic!("{found:?}") };
        let card = found.things[0].bounds.unwrap();
        assert_eq!((pair.a, pair.b), (1, 2));
        // They share all but the 30 units that one stands to the right, and all of their height.
        assert!((pair.overlap[0] - (card.w - 30.0)).abs() < 0.01 && (pair.overlap[1] - card.h).abs() < 0.01);
        assert!((pair.clear[0] - (card.w - 30.0 + GAP)).abs() < 0.01, "{pair:?}");
        assert!(found.close.is_empty());
        assert!(found.words().contains("\nOverlaps: #1 and #2 by "), "{}", found.words());
        // Gone that far along x, nothing is left to say.
        let apart = facts(&cards(30.0 + pair.clear[0] + 0.5), &[], GAP, None).unwrap();
        assert_eq!((apart.overlaps.len(), apart.close.len()), (0, 0), "{apart:?}");
        // The free place is the shortest way out: the second card, straight down or up past the first.
        let (n, [x, y]) = pair.free.unwrap();
        assert_eq!((n, x), (2, 30.0));
        assert!((y.abs() - (card.h + GAP).ceil() - 1.0).abs() < 1.0, "{pair:?}");
        assert!(apart.words().ends_with("\nNothing that can be moved overlaps or stands closer than 20."));
    }

    #[test]
    fn things_that_stand_close_are_named_with_the_room_between_them() {
        let stage = board(json!([
            {"kind": "card", "id": "a", "title": "Form", "at": [0, 0]},
            {"kind": "card", "id": "b", "title": "Form", "at": [0, 300]},
        ]));
        let card = facts(&stage, &[], GAP, None).unwrap().things[0].bounds.unwrap();
        let near = board(json!([
            {"kind": "card", "id": "a", "title": "Form", "at": [0, 0]},
            {"kind": "card", "id": "b", "title": "Form", "at": [card.w + 10.0, 0]},
        ]));
        let close = facts(&near, &[], GAP, None).unwrap();
        let [pair] = &close.close[..] else { panic!("{close:?}") };
        assert!((pair.apart - 10.0).abs() < 0.01 && (pair.clear[0] - 10.0).abs() < 0.01, "{pair:?}");
        assert!(close.overlaps.is_empty());
        assert!(close.words().contains("\nCloser than 20: #1 and #2, 10 apart, clear after 10 along x"));
        let width = card.w.ceil();
        assert_eq!(pair.free, Some((2, [(card.w + 10.0 + 11.0).round(), 0.0])), "{width}");
        // With less room asked for, they are far enough.
        assert!(facts(&near, &[], 5.0, None).unwrap().close.is_empty());
        assert!(facts(&near, &[], -1.0, None).is_err() && facts(&near, &[], f32::NAN, None).is_err());
    }

    #[test]
    fn a_free_place_is_clear_of_the_neighbours_too() {
        // Three in a row. The one in the middle lies on the left one and has a neighbour close on its right, so going
        // right would only move the trouble along.
        let row = |middle: [f32; 2]| {
            board(json!([
                {"kind": "card", "id": "a", "title": "Form", "at": [0, 0]},
                {"kind": "card", "id": "b", "title": "Form", "at": middle},
                {"kind": "card", "id": "c", "title": "Form", "at": [330, 0]},
            ]))
        };
        let found = facts(&row([150.0, 0.0]), &[], GAP, None).unwrap();
        let [pair] = &found.overlaps[..] else { panic!("{found:?}") };
        let (n, at) = pair.free.unwrap();
        // Along x the shortest ways end too close to a neighbour, so it is sent up or down instead, or another goes.
        let stage = match n {
            1 => board(json!([
                {"kind": "card", "id": "a", "title": "Form", "at": at},
                {"kind": "card", "id": "b", "title": "Form", "at": [150, 0]},
                {"kind": "card", "id": "c", "title": "Form", "at": [330, 0]},
            ])),
            2 => row(at),
            n => panic!("#{n} is not one of the two"),
        };
        let after = facts(&stage, &[&format!("#{n}")], GAP, None).unwrap();
        assert_eq!((after.overlaps.len(), after.close.len()), (0, 0), "{}", after.words());
        assert!(found.words().contains(&format!(", free: #{n} at:[{:.0},{:.0}]", at[0], at[1])), "{}", found.words());
        assert!(found.words().ends_with("Move one thing there, then measure again."));
        // Hemmed in on every side, there is no such place, and that is said.
        let mut things = vec![json!({"kind": "card", "id": "m", "title": "Form", "at": [0, 0]})];
        things.push(json!({"kind": "card", "id": "n", "title": "Form", "at": [10, 0]}));
        for (i, at) in [[-170, 0], [180, 0], [0, -100], [10, 100], [-170, -100], [180, 100], [-170, 100], [180, -100]]
            .iter()
            .enumerate()
        {
            things.push(json!({"kind": "card", "id": format!("w{i}"), "title": "Form", "at": at}));
        }
        let hemmed = facts(&board(Value::Array(things)), &["m"], GAP, None).unwrap();
        let pair = hemmed.overlaps.iter().find(|pair| (pair.a, pair.b) == (1, 2)).unwrap();
        assert_eq!(pair.free, None, "{}", hemmed.words());
        assert!(hemmed.words().contains("no free place one straight move away"));
    }

    #[test]
    fn a_free_place_is_clear_where_it_is_said_in_whole_units() {
        // The second card lies on the first, a little off whole units. Straight down it would come to lie just clear
        // of the third, but the place is said rounded, and there it is too close.
        let high = facts(&board(json!([{"kind": "card", "id": "a", "title": "Form", "at": [0, 0]}])), &[], GAP, None)
            .unwrap()
            .things[0]
            .bounds
            .unwrap()
            .h;
        let step = (high + GAP - 0.75).ceil() + 1.0;
        let cards = |second: [f32; 2]| {
            board(json!([
                {"kind": "card", "id": "a", "title": "Form", "at": [0, 0]},
                {"kind": "card", "id": "b", "title": "Form", "at": second},
                {"kind": "card", "id": "c", "title": "Form", "at": [10, 0.75 + step + high + GAP + 0.125]},
            ]))
        };
        let found = facts(&cards([10.0, 0.75]), &[], GAP, None).unwrap();
        let [pair] = &found.overlaps[..] else { panic!("{found:?}") };
        // So another way is named: here the first card goes up instead.
        assert_eq!((pair.free, found.close.len()), (Some((1, [0.0, -step])), 0), "{found:?}");
        let after = facts(&cards([10.0, (0.75 + step).round()]), &[], GAP, None).unwrap();
        assert_eq!(after.close.len(), 1, "the place straight down is too close to the third: {after:?}");
    }

    #[test]
    fn a_heap_of_things_is_counted_whole_but_places_are_sought_only_for_the_pairs_that_are_named() {
        let notes: Vec<Value> =
            (0..40).map(|i| json!({"kind": "note", "id": format!("n{i}"), "text": "x", "at": [0, 0]})).collect();
        let facts = facts(&board(Value::Array(notes)), &[], GAP, None).unwrap();
        assert_eq!(facts.overlaps.len(), 40 * 39 / 2);
        // Each of the first ones can leave the heap in one move. Beyond them nothing is sought, and the words count them.
        assert!(facts.overlaps[..PAIRS].iter().all(|pair| pair.free.is_some()));
        assert!(facts.overlaps[PAIRS..].iter().all(|pair| pair.free.is_none()));
        assert!(facts.words().contains(&format!("and {} more", 40 * 39 / 2 - PAIRS)));
    }

    #[test]
    fn a_kanban_places_its_tasks_itself_so_none_is_named_as_too_close() {
        let stage = stage(json!([
            {"op": "open", "surface": "s", "module": "kanban"},
            {"kind": "column", "id": "todo", "title": "To do"},
            {"kind": "task", "id": "a", "column": "todo", "title": "Form"},
            {"kind": "task", "id": "b", "column": "todo", "title": "Confirm"},
        ]));
        let found = facts(&stage, &[], GAP, None).unwrap();
        let tasks = found.things.iter().filter(|seen| seen.kind == "task");
        assert!(tasks.clone().count() == 2 && tasks.clone().all(|seen| seen.movable && seen.bounds.is_some()));
        assert_eq!((found.overlaps.len(), found.close.len()), (0, 0), "{found:?}");
        let words = found.words();
        assert!(words.ends_with("so nothing is named as overlapping or too close."), "{words}");
        assert!(!words.contains("free"), "{words}");
    }

    #[test]
    fn a_part_of_a_sketch_lies_on_its_whole_and_is_not_an_overlap() {
        let stage = stage(json!([
            {"op": "open", "surface": "s", "module": "sketch"},
            {"kind": "box", "id": "house", "at": [400, 380], "size": [300, 220]},
            {"kind": "box", "id": "door", "on": "house", "at": [400, 440], "size": [60, 100]},
            {"kind": "oval", "id": "knob", "on": "door", "at": [420, 440], "size": [10, 10]},
            {"kind": "box", "id": "shed", "at": [520, 380], "size": [120, 100]},
        ]));
        let found = facts(&stage, &[], GAP, None).unwrap();
        let pairs: Vec<_> = found.overlaps.iter().chain(&found.close).map(|pair| (pair.a, pair.b)).collect();
        // The door in the house and the knob on the door are as they are meant. The shed is in the way of the house.
        assert_eq!(pairs, [(1, 4)], "{found:?}");
    }

    #[test]
    fn a_board_that_the_canvas_arranged_has_nothing_to_report() {
        let mut things = Vec::new();
        for i in 0..12 {
            things.push(json!({"kind": "card", "id": format!("c{i}"), "title": format!("Step {i}")}));
            if i > 0 {
                things.push(json!({"kind": "link", "from": format!("c{}", i - 1), "to": format!("c{i}")}));
            }
        }
        let facts = facts(&board(Value::Array(things)), &[], GAP, None).unwrap();
        assert_eq!(facts.things.len(), 23);
        assert_eq!((facts.overlaps.len(), facts.close.len()), (0, 0), "{}", facts.words());
    }

    #[test]
    fn a_group_and_a_link_are_listed_and_never_compared() {
        let stage = board(json!([
            {"kind": "card", "id": "a", "title": "Form", "at": [0, 0]},
            {"kind": "card", "id": "b", "title": "Confirm", "at": [400, 0]},
            {"kind": "link", "id": "l", "from": "a", "to": "b"},
            {"kind": "group", "id": "g", "title": "Start", "of": ["a", "b"]},
        ]));
        let facts = facts(&stage, &[], GAP, None).unwrap();
        let of = |id: &str| facts.things.iter().find(|seen| seen.id == id).unwrap();
        // The group is drawn around its members and the link between them, so both lie on the cards.
        assert!(of("g").bounds.unwrap().overlaps(&of("a").bounds.unwrap()));
        assert!(of("l").bounds.is_some() && !of("l").movable && !of("g").movable && of("a").movable);
        assert_eq!((facts.overlaps.len(), facts.close.len()), (0, 0), "{}", facts.words());
    }

    #[test]
    fn each_thing_says_how_much_of_it_is_on_the_screen() {
        let stage = board(json!([
            {"kind": "card", "id": "a", "title": "Form", "at": [0, 0]},
            {"kind": "card", "id": "b", "title": "Confirm", "at": [400, 0]},
            {"kind": "card", "id": "c", "title": "Welcome", "at": [800, 0]},
        ]));
        let seen = |report| -> Vec<Option<Within>> {
            facts(&stage, &[], GAP, report).unwrap().things.iter().map(|seen| seen.view).collect()
        };
        // The frame ends in the middle of the second card.
        let cut = looks_at([-200.0, -200.0, 600.0, 400.0], false);
        assert_eq!(seen(Some(cut.clone())), [Some(Within::Full), Some(Within::Part), Some(Within::Not)]);
        let words = facts(&stage, &[], GAP, Some(cut.clone())).unwrap().words();
        assert!(words.contains("\nView: frame [-200,-200,600,400], zoom 1.00, size 600x400 pixels."), "{words}");
        assert!(words.contains(" in full\n") && words.contains(" in part\n") && words.contains(" not in view"));
        // A view that fits itself shows everything, wherever its frame was.
        assert_eq!(seen(Some(looks_at([-200.0, -200.0, 600.0, 400.0], true))), [Some(Within::Full); 3]);
        // Without a report nothing is said about it.
        assert_eq!(seen(None), [None; 3]);
        let words = facts(&stage, &[], GAP, None).unwrap().words();
        assert!(words.contains("\nView: unknown, no window has said what it shows.") && !words.contains(" in full"));
    }

    #[test]
    fn only_the_things_that_were_asked_for_and_their_pairs_are_named() {
        let stage = board(json!([
            {"kind": "card", "id": "a", "title": "Form", "at": [0, 0]},
            {"kind": "card", "id": "b", "title": "Form", "at": [20, 0]},
            {"kind": "card", "id": "c", "title": "Form", "at": [1000, 0]},
            {"kind": "card", "id": "d", "title": "Form", "at": [1020, 0]},
        ]));
        let pairs = |chosen: &[&str]| -> Vec<(u32, u32)> {
            facts(&stage, chosen, GAP, None).unwrap().overlaps.iter().map(|pair| (pair.a, pair.b)).collect()
        };
        assert_eq!(pairs(&[]), [(1, 2), (3, 4)]);
        // By id or by number, and a pair counts when one of its two is meant.
        assert_eq!(pairs(&["a"]), [(1, 2)]);
        assert_eq!(pairs(&["#4"]), [(3, 4)]);
        let both = facts(&stage, &["#4", "a"], GAP, None).unwrap();
        assert_eq!(both.things.iter().map(|seen| seen.n).collect::<Vec<_>>(), [1, 4]);
        assert_eq!(facts(&stage, &["e"], GAP, None).unwrap_err(), "there is no `e` on surface `s`");
    }

    #[test]
    fn a_scene_in_space_has_no_flat_places() {
        let stage = stage(json!([
            {"op": "open", "surface": "s", "module": "space", "title": "Model"},
            {"kind": "box", "id": "a", "size": [1, 1, 1]},
        ]));
        let facts = facts(&stage, &[], GAP, None).unwrap();
        assert!(facts.space && facts.things[0].bounds.is_none());
        let words = facts.words();
        assert!(words.contains("This surface is in space") && words.ends_with("\n#1 a box"), "{words}");
        let surface = stage.current().unwrap();
        assert_eq!(region(&stage, surface, &Region::All, None), Ok(None));
        assert!(region(&stage, surface, &Region::Rect(Rect::new(0.0, 0.0, 10.0, 10.0)), None).is_err());
        assert_eq!(pixels(None, 1024), [1024, 576]);
    }

    #[test]
    fn the_words_for_a_small_board() {
        let stage = board(json!([
            {"kind": "card", "id": "form", "title": "Form", "at": [0, 0]},
            {"kind": "card", "id": "mail", "title": "Form", "at": [40, 10]},
        ]));
        let facts = facts(&stage, &[], GAP, None).unwrap();
        let (a, b) = (facts.things[0].bounds.unwrap(), facts.things[1].bounds.unwrap());
        let (w, h) = (a.w - 40.0, a.h - 10.0);
        let expected = format!(
            "Surface `s`: board \"Sign-up\", 2 things. Surface units, x right, y down. `at` is the centre of a thing and is what {{\"op\":\"set\",\"id\":…,\"at\":[x,y]}} sets. `bounds` is [left,top,width,height] of what is drawn.\n\
             Everything drawn: {}.\n\
             View: unknown, no window has said what it shows.\n\
             #1 form card at:[0,0] bounds:{}\n\
             #2 mail card at:[40,10] bounds:{}\n\
             Overlaps: #1 and #2 by {w:.0}x{h:.0}, clear after {:.0} along x or {:.0} along y, free: #2 at:[40,{:.0}].\n\
             A `free` place is clear of everything that can be moved, as it stands now. Move one thing there, then measure again.",
            list(&facts.bounds),
            list(&a),
            list(&b),
            (w + GAP).ceil(),
            (h + GAP).ceil(),
            10.0 + (h + GAP).ceil() + 1.0
        );
        assert_eq!(facts.words(), expected);
    }

    #[test]
    fn a_picture_shows_what_was_asked_for_and_keeps_its_shape_within_the_limits() {
        let stage = board(json!([
            {"kind": "card", "id": "a", "title": "Form", "at": [0, 0]},
            {"kind": "card", "id": "b", "title": "Confirm", "at": [400, 0]},
        ]));
        let surface = stage.current().unwrap();
        let of = |region: Region, report: Option<&Report>| super::region(&stage, surface, &region, report);
        let card = facts(&stage, &[], GAP, None).unwrap().things[0].bounds.unwrap();
        // A thing, with what stands around it.
        assert_eq!(of(Region::Things(vec!["#1".into()]), None), Ok(Some(card.grow(AROUND))));
        assert!(of(Region::Things(vec!["z".into()]), None).is_err());
        // Everything reaches from the first card to the second.
        let all = of(Region::All, None).unwrap().unwrap();
        assert!(all.x < card.x && all.right() > 400.0 + card.w / 2.0, "{all:?}");
        // The view is the frame of the page, or everything if that page fits itself. Unknown, it is a mistake.
        assert!(of(Region::View, None).is_err());
        let frame = looks_at([10.0, 20.0, 300.0, 200.0], false);
        assert_eq!(of(Region::View, Some(&frame)), Ok(Some(Rect::new(10.0, 20.0, 300.0, 200.0))));
        assert_eq!(of(Region::View, Some(&looks_at([10.0, 20.0, 300.0, 200.0], true))), Ok(Some(all)));
        for wrong in [[0.0, 0.0, 0.0, 10.0], [0.0, 0.0, 10.0, -5.0], [f32::NAN, 0.0, 10.0, 10.0], [0.0, 0.0, 1e9, 10.0]]
        {
            let [x, y, w, h] = wrong;
            assert!(of(Region::Rect(Rect::new(x, y, w, h)), None).is_err(), "{wrong:?}");
        }
        assert_eq!(pixels(Some(&Rect::new(0.0, 0.0, 200.0, 100.0)), 1024), [1024, 512]);
        // Never wider or narrower than allowed, and a tall one is as high as allowed and narrower for it.
        assert_eq!(pixels(Some(&Rect::new(0.0, 0.0, 200.0, 100.0)), 9000), [1280, 640]);
        assert_eq!(pixels(Some(&Rect::new(0.0, 0.0, 200.0, 100.0)), 1), [256, 128]);
        assert_eq!(pixels(Some(&Rect::new(0.0, 0.0, 100.0, 400.0)), 1024), [320, 1280]);
        assert_eq!(pixels(Some(&Rect::new(0.0, 0.0, 10_000.0, 1.0)), 1024), [1024, 16]);
    }
}
