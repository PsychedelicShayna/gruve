//! Scenes in three dimensions: how things are built and where they are in relation to each other.
//!
//! The assistant composes simple solids. The painter lights them, turns them and keeps their labels readable; it finds
//! the distance from which everything is in view, so coordinates can be in whatever unit suits the subject.

use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, PI};

use serde_json::{Value, json};

use super::Module;
use crate::scene::{Enter, Form, Node, Rect, Scene, Shape, Space};
use crate::schema::{self, Field, Kind, Spot, Type};
use crate::stage::{Surface, Thing};
use crate::text::{self, Font, Style};

const LABEL: Style = Style { font: Font::Body, size: 17.0, weight: 600 };
const LEADING: f32 = 1.2;

const AT: Field = Field::new("at", Type::Spot).about(
    "its centre, [x, y, z]; or on, above, below, left of, right of, behind, in front of, inside a thing, or between a and b",
);
const COLOR: Field = Field::new("color", Type::Color);
const TEXT: Field = Field::new("text", Type::Text).about("a label");
const GLASS: Field = Field::new("glass", Type::Choice(&["yes", "no"])).about("lets you see what is inside");
const SIZE: Field =
    Field::new("size", Type::Extent).about("[width, height, depth], or one number for all; 1 if left out");
const THICK: Field = Field::new("thick", Type::Number);
const AXIS: Field = Field::new("axis", Type::Choice(&["x", "y", "z"])).about("the way it points, y if left out");

const KINDS: &[Kind] = &[
    Kind {
        name: "ball",
        about: "a sphere, or an egg if its size has three numbers",
        fields: &[TEXT, AT, SIZE, COLOR, GLASS],
    },
    Kind { name: "box", about: "a block, a wall, a plate", fields: &[TEXT, AT, SIZE, COLOR, GLASS] },
    Kind {
        name: "cylinder",
        about: "a pillar, a disc, a wheel, a cone",
        fields: &[
            TEXT,
            AT,
            SIZE.about("[width, length along its axis, width], or one number for all; 1 if left out"),
            Field::new("top", Type::Number).about("how wide the top is compared to the bottom; 0 makes a cone"),
            AXIS,
            COLOR,
            GLASS,
        ],
    },
    Kind {
        name: "ring",
        about: "a hoop, an orbit, a tyre",
        fields: &[TEXT, AT, Field::new("size", Type::Number).about("its width; 1 if left out"), THICK, AXIS, COLOR],
    },
    Kind {
        name: "line",
        about: "a straight rod or an arrow; it follows the things it joins",
        fields: &[
            Field::new("from", Type::End).required().about("a thing or [x, y, z]"),
            Field::new("to", Type::End).required(),
            TEXT,
            THICK,
            Field::new("arrow", Type::Choice(&["none", "end", "both"])),
            COLOR,
        ],
    },
    Kind {
        name: "path",
        about: "a smooth tube through points: a pipe, a route, a helix",
        fields: &[
            Field::new("points", Type::Points).required().about("[[x, y, z], ...]"),
            TEXT,
            THICK,
            COLOR,
            Field::new("closed", Type::Choice(&["yes", "no"])),
        ],
    },
    Kind {
        name: "text",
        about: "words that float in space",
        fields: &[Field::new("text", Type::Text).required(), AT, COLOR],
    },
];

const OPTIONS: &[Field] = &[
    Field::new("view", Type::Choice(&["corner", "front", "right", "left", "back", "above"]))
        .about("where you look from"),
    Field::new("turn", Type::Choice(&["yes", "no"])).about("turns slowly by itself"),
];

pub struct InSpace;

impl Module for InSpace {
    fn name(&self) -> &'static str {
        "space"
    }

    fn purpose(&self) -> &'static str {
        "things in three dimensions: how something is built or arranged, rooms, machines, molecules, planets, geometry"
    }

    fn kinds(&self) -> &'static [Kind] {
        KINDS
    }

    fn options(&self) -> &'static [Field] {
        OPTIONS
    }

    fn guide(&self) -> &'static str {
        "x goes right, y up and z towards the person. Use any unit; everything is brought into view. Build from simple \
         solids that touch, and describe places by neighbours where you can, so that nothing floats by accident. Label \
         the parts you talk about, not every one. Exaggerate small things that matter, and say so.\n\
         Example: [{\"op\":\"open\",\"surface\":\"desk\",\"module\":\"space\",\"title\":\"A desk\"},\
         {\"kind\":\"box\",\"id\":\"top\",\"at\":[0,7,0],\"size\":[14,0.6,7],\"color\":\"amber\",\"text\":\"Desk\"},\
         {\"kind\":\"box\",\"id\":\"leg\",\"at\":[-6,3.4,0],\"size\":[0.6,6.6,6],\"color\":\"ink\"},\
         {\"kind\":\"box\",\"id\":\"leg2\",\"at\":[6,3.4,0],\"size\":[0.6,6.6,6],\"color\":\"ink\"},\
         {\"kind\":\"cylinder\",\"id\":\"shade\",\"at\":[-4,11.5,0],\"size\":[3,2,3],\"top\":0.4,\"color\":\"coral\",\"text\":\"Lamp\"},\
         {\"kind\":\"line\",\"id\":\"stand\",\"from\":[-4,7.3,0],\"to\":\"shade\"},\
         {\"kind\":\"ball\",\"id\":\"globe\",\"at\":\"on top\",\"size\":2.4,\"color\":\"sky\"}]"
    }

    fn tidies(&self) -> bool {
        false
    }

    fn settle(&self, surface: &mut Surface) -> Result<(), String> {
        for thing in &surface.things {
            for field in ["from", "to"] {
                let other = thing.props.get(field).and_then(Value::as_str).and_then(|id| surface.thing(id));
                if other.is_some_and(|t| matches!(t.kind.as_str(), "line" | "path")) {
                    return Err(format!("`{field}` of `{}` cannot be a line or a path; use a point", thing.id));
                }
            }
            measured(thing)?;
        }
        place(surface)?;
        for thing in &surface.things {
            if thing.kind == "line" && ends(surface, thing).is_none() {
                return Err(format!("both ends of `{}` are in the same place, so there is nothing to draw", thing.id));
            }
        }
        Ok(())
    }

    fn paint(&self, surface: &Surface) -> Scene {
        let mut space = Space {
            low: [f64::MAX; 3],
            high: [f64::MIN; 3],
            view: match surface.options.get("view").and_then(Value::as_str) {
                Some("front") => [0.0, 0.08],
                Some("right") => [FRAC_PI_2, 0.08],
                Some("back") => [PI, 0.08],
                Some("left") => [-FRAC_PI_2, 0.08],
                Some("above") => [0.0, 1.5],
                _ => [0.55, 0.42],
            },
            turn: surface.options.get("turn").is_some_and(|t| t == "yes"),
            spots: vec![],
        };
        let solids: Vec<_> = surface.things.iter().filter(|t| is_solid(t)).collect();
        let solids: Vec<_> = solids.into_iter().filter_map(|t| Some((t.id.as_str(), body(surface, t)?))).collect();
        let nodes = surface.things.iter().filter_map(|thing| painted(surface, thing, &solids, &mut space)).collect();
        if space.low[0] > space.high[0] {
            (space.low, space.high) = ([-1.0; 3], [1.0; 3]);
        }
        Scene { bounds: Rect::default(), dots: false, nodes, space: Some(space) }
    }

    /// Dragging turns the scene. Things are moved with words, because a pointer has no depth.
    fn gesture(&self, _surface: &Surface, _id: &str, _gesture: super::Gesture) -> Vec<Value> {
        vec![]
    }
}

type Point = [f64; 3];

fn number(thing: &Thing, field: &str) -> Option<f64> {
    thing.props.get(field)?.as_f64()
}

/// Refuses sizes that would leave nothing to see, or something else than what was asked for.
fn measured(thing: &Thing) -> Result<(), String> {
    let id = &thing.id;
    let sizes = if thing.kind == "ring" { &["size", "thick"][..] } else { &["thick"] };
    for field in sizes {
        if number(thing, field).is_some_and(|n| !(schema::TINY..=schema::FAR).contains(&n)) {
            return Err(format!("`{field}` of `{id}` has to be above 0; the smallest is {}", schema::TINY));
        }
    }
    if number(thing, "top").is_some_and(|n| !(0.0..=100.0).contains(&n)) {
        return Err(format!("`top` of `{id}` goes from 0, a point, over 1, as wide as the bottom, to 100"));
    }
    if way(thing).is_some_and(|points| points.len() < 2) {
        return Err(format!("all `points` of `{id}` are in the same place; give at least two different ones"));
    }
    Ok(())
}

/// The size of a thing that has a place: the width, height and depth of the box around it.
fn extent(thing: &Thing) -> Point {
    let size = schema::extent(thing.props.get("size")).unwrap_or([1.0; 3]);
    let along = |long: f64, wide: f64| match thing.text("axis") {
        "x" => [long, wide, wide],
        "z" => [wide, wide, long],
        _ => [wide, long, wide],
    };
    match thing.kind.as_str() {
        "cylinder" => along(size[1], size[0] * top(thing).max(1.0)),
        "ring" => along(ring_width(thing, size[0]), size[0] + ring_width(thing, size[0])),
        "text" => [0.0; 3],
        _ => size,
    }
}

/// How wide the top of a cylinder is compared to its bottom.
fn top(thing: &Thing) -> f64 {
    number(thing, "top").unwrap_or(1.0)
}

fn ring_width(thing: &Thing, size: f64) -> f64 {
    number(thing, "thick").unwrap_or(size * 0.04).min(size)
}

fn is_solid(thing: &Thing) -> bool {
    matches!(thing.kind.as_str(), "ball" | "box" | "cylinder")
}

/// Whether it has a place of its own. A line or a path is where its points are.
fn has_place(thing: &Thing) -> bool {
    !matches!(thing.kind.as_str(), "line" | "path")
}

/// The box around a thing that is somewhere: its middle and its size.
#[derive(Clone, Copy)]
struct Body {
    at: Point,
    size: Point,
}

impl Body {
    fn around(points: &[Point], wide: f64) -> Self {
        let edge = |i: usize, pick: fn(f64, f64) -> f64| points.iter().map(|p| p[i]).reduce(pick).unwrap_or_default();
        let (low, high): (Point, Point) =
            (std::array::from_fn(|i| edge(i, f64::min)), std::array::from_fn(|i| edge(i, f64::max)));
        Body { at: middle(low, high), size: std::array::from_fn(|i| high[i] - low[i] + wide) }
    }
}

fn body(surface: &Surface, thing: &Thing) -> Option<Body> {
    match thing.kind.as_str() {
        "line" => {
            let (from, to) = ends(surface, thing)?;
            // The head of an arrow is wider than its rod.
            let wide = if matches!(thing.text("arrow"), "both" | "end") { 3.8 } else { 1.0 };
            Some(Body::around(&[from, to], rod_width(thing, away(from, to)) * wide))
        }
        "path" => {
            let (course, thick) = tube(thing)?;
            Some(Body::around(&course, thick))
        }
        _ => Some(Body { at: schema::point(thing.props.get("at")?)?, size: extent(thing) }),
    }
}

fn rod_width(thing: &Thing, long: f64) -> f64 {
    number(thing, "thick").unwrap_or(long * 0.018).min(long)
}

/// The points of a path. One that is given twice in a row has no direction from the one to the other, so it counts once.
fn way(thing: &Thing) -> Option<Vec<Point>> {
    let mut points = schema::points(thing.props.get("points")?)?;
    points.dedup_by(|next, last| away(*next, *last) < schema::TINY);
    if is_closed(thing, &points) && away(points[0], points[points.len() - 1]) < schema::TINY {
        points.pop();
    }
    Some(points)
}

/// Whether a path leads back to its beginning. Between two points that would be the same way back.
fn is_closed(thing: &Thing, points: &[Point]) -> bool {
    thing.text("closed") == "yes" && points.len() > 2
}

/// The course that a path takes, and how thick it is.
fn tube(thing: &Thing) -> Option<(Vec<Point>, f64)> {
    let points = way(thing)?;
    let long: f64 = points.windows(2).map(|p| away(p[0], p[1])).sum();
    let thick = number(thing, "thick").unwrap_or(long * 0.012);
    Some((smooth(&points, is_closed(thing, &points)), thick))
}

/// Points on the smooth course through these, as the painter draws it. In its bends it leaves the box around them.
fn smooth(points: &[Point], closed: bool) -> Vec<Point> {
    let count = points.len();
    if count < 3 {
        return points.to_vec();
    }
    let at =
        |i: usize| if closed { points[(i + count - 1) % count] } else { points[i.saturating_sub(1).min(count - 1)] };
    let mut course = Vec::new();
    for i in 0..if closed { count } else { count - 1 } {
        let [a, b, c, d] = [0, 1, 2, 3].map(|k| at(i + k));
        for t in (0..8).map(|step| f64::from(step) / 8.0) {
            course.push(std::array::from_fn(|k| {
                let bend = (2.0 * a[k] - 5.0 * b[k] + 4.0 * c[k] - d[k]) * t * t;
                0.5 * (2.0 * b[k] + (c[k] - a[k]) * t + bend + (3.0 * b[k] - a[k] - 3.0 * c[k] + d[k]) * t.powi(3))
            }));
        }
    }
    course.extend(points.last().filter(|_| !closed));
    course
}

/// Turns every place in words into coordinates.
fn place(surface: &mut Surface) -> Result<(), String> {
    let order = order(surface)?;
    let index: HashMap<_, _> = surface.things.iter().enumerate().map(|(i, t)| (t.id.clone(), i)).collect();
    // What has no place goes to the right of everything, level with the first thing.
    let mut placed = surface.things.iter().filter(|t| has_place(t)).filter_map(|t| body(surface, t));
    let first = placed.next();
    let mut row = first.map(|first| {
        let edge = |b: Body| b.at[0] + b.size[0] / 2.0;
        [placed.map(edge).fold(edge(first), f64::max), first.at[1], first.at[2]]
    });
    for i in order {
        let thing = &surface.things[i];
        let own = extent(thing);
        let around = |id: &str| body(surface, &surface.things[*index.get(id)?]);
        let to = match thing.props.get("at").and_then(Spot::parse) {
            Some(Spot::Point(_)) => continue,
            Some(Spot::Beside(id, direction)) => around(&id).map(|Body { at, size }| {
                // Side by side with a little air, but resting when it is `on` something.
                let air =
                    if direction.air { 0.35 * own.iter().chain(&size).fold(0.0, |a: f64, b| a.max(*b)) } else { 0.0 };
                std::array::from_fn(|i| at[i] + direction.way[i] * ((size[i] + own[i]) / 2.0 + air))
            }),
            Some(Spot::Between(a, b)) => around(&a).zip(around(&b)).map(|(a, b)| middle(a.at, b.at)),
            None => None,
        };
        let to: Point =
            to.unwrap_or_else(|| row.map_or([0.0, own[1] / 2.0, 0.0], |[right, y, z]| [right + own[0] * 0.8, y, z]));
        // Fine enough for the smallest things, and without the noise at the end of a sum.
        let to = to.map(|v| (v * 1e7).round() / 1e7);
        if to.iter().any(|v| v.abs() > schema::FAR) {
            return Err(format!(
                "`{}` would be at {to:?}, and coordinates end at {}; use a bigger unit or put its neighbour elsewhere",
                thing.id,
                schema::FAR
            ));
        }
        let edge = to[0] + own[0] / 2.0;
        row = Some(row.map_or([edge, to[1], to[2]], |[right, y, z]| [right.max(edge), y, z]));
        surface.things[i].props.insert("at".into(), json!(to));
    }
    Ok(())
}

/// The things that still need coordinates, each after everything its own place depends on. What only says that it exists
/// comes as late as possible, because it goes where nothing else is.
fn order(surface: &Surface) -> Result<Vec<usize>, String> {
    struct Order<'a> {
        things: &'a [Thing],
        needs: Vec<Vec<usize>>,
        /// Whether a thing is done, or `None` while its needs are looked at.
        done: Vec<Option<bool>>,
        order: Vec<usize>,
    }
    impl Order<'_> {
        fn visit(&mut self, i: usize, all: bool) -> Result<bool, String> {
            let thing = &self.things[i];
            match self.done[i] {
                Some(true) => return Ok(true),
                None => {
                    let id = &thing.id;
                    return Err(format!(
                        "the place of `{id}` leads back to itself; give one of the things it depends on [x, y, z]"
                    ));
                }
                Some(false) => {}
            }
            let placed = !has_place(thing) || thing.props.contains_key("at");
            if !placed && !all {
                return Ok(false);
            }
            self.done[i] = None;
            for need in self.needs[i].clone() {
                if !self.visit(need, all)? {
                    self.done[i] = Some(false);
                    return Ok(false);
                }
            }
            self.done[i] = Some(true);
            if has_place(thing) {
                self.order.push(i);
            }
            Ok(true)
        }
    }

    let things = &surface.things;
    let index: HashMap<_, _> = things.iter().enumerate().map(|(i, t)| (t.id.as_str(), i)).collect();
    let needs = things.iter().map(|thing| {
        let spot = thing.props.get("at").and_then(Spot::parse);
        let names = match &spot {
            Some(spot) => spot.neighbours(),
            None => ["from", "to"].into_iter().map(|end| thing.text(end)).collect(),
        };
        names.into_iter().filter_map(|name| index.get(name).copied()).collect()
    });
    let mut order = Order { things, needs: needs.collect(), done: vec![Some(false); things.len()], order: vec![] };
    for all in [false, true] {
        for i in 0..things.len() {
            order.visit(i, all)?;
        }
    }
    Ok(order.order)
}

fn middle(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| f64::midpoint(a[i], b[i]))
}

fn away(a: Point, b: Point) -> f64 {
    a.iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum::<f64>().sqrt()
}

/// Where a line begins and ends, if those are two places.
fn ends(surface: &Surface, thing: &Thing) -> Option<(Point, Point)> {
    let end = |field: &str| match thing.props.get(field)? {
        Value::String(id) => schema::point(surface.thing(id)?.props.get("at")?),
        point => schema::point(point),
    };
    let ends = (end("from")?, end("to")?);
    (away(ends.0, ends.1) >= schema::TINY / 2.0).then_some(ends)
}

/// How far a line has to stop before the middle of what it points at, so that its head can be seen.
fn reach(surface: &Surface, thing: &Thing, field: &str, toward: Point, from: Point) -> f64 {
    let Some(other) = thing.props.get(field).and_then(Value::as_str).and_then(|id| surface.thing(id)) else {
        return 0.0;
    };
    let (size, long) = (extent(other), away(toward, from));
    // In halves of its size, so that a round body has a radius of 1.
    let way: Point = std::array::from_fn(|i| (from[i] - toward[i]) / long * 2.0 / size[i]);
    let across = |sides: &[usize]| sides.iter().map(|i| way[*i].powi(2)).sum::<f64>().sqrt();
    let flat = |sides: &[usize]| sides.iter().map(|i| way[*i].abs()).fold(0.0, f64::max);
    let nearness = match other.kind.as_str() {
        "ball" => across(&[0, 1, 2]),
        "cylinder" | "ring" => {
            let (axis, sides) = match other.text("axis") {
                "x" => (0, [1, 2]),
                "z" => (2, [0, 1]),
                _ => (1, [0, 2]),
            };
            if other.kind == "ring" {
                // How steep the way is, and whether it meets the round tube or passes it through the hole.
                let (tube, course) = (size[axis] / 2.0, (size[sides[0]] - size[axis]) / 2.0);
                let steep = (from[axis] - toward[axis]).abs() / long;
                let depth = tube.powi(2) - (course * steep).powi(2);
                if depth >= 0.0 {
                    return course * (1.0 - steep.powi(2)).max(0.0).sqrt() + depth.sqrt();
                }
            }
            // Its half width goes from `middle - slope` at the bottom to `middle + slope` at the top.
            let top = if other.kind == "cylinder" { top(other) } else { 1.0 };
            let widest = top.max(1.0) * 2.0;
            let (middle, slope) = ((1.0 + top) / widest, (top - 1.0) / widest);
            ((across(&sides) - slope * way[axis]) / middle).max(way[axis].abs())
        }
        _ => flat(&[0, 1, 2]),
    };
    1.0 / nearness
}

/// Whether something stands on the middle of this thing.
fn covered(id: &str, Body { at, size }: Body, solids: &[(&str, Body)]) -> bool {
    let top = at[1] + size[1] / 2.0;
    solids.iter().filter(|(other, _)| *other != id).any(|(_, Body { at: there, size: by })| {
        let over = [0, 2].iter().all(|i| (there[*i] - at[*i]).abs() < by[*i] / 2.0);
        let foot = there[1] - by[1] / 2.0;
        // A cover around the whole thing does not stand on it.
        over && there[1] > top && foot > at[1] && foot < top + size[1].max(by[1])
    })
}

fn painted(surface: &Surface, thing: &Thing, solids: &[(&str, Body)], space: &mut Space) -> Option<Node> {
    let color = match thing.text("color") {
        "" if matches!(thing.kind.as_str(), "line" | "text") => "ink",
        "" => "sky",
        color => color,
    };
    let fill = if thing.text("glass") == "yes" { format!("{color}/30") } else { color.to_owned() };
    let whole = body(surface, thing)?;
    let Body { at, size } = whole;
    for i in 0..3 {
        space.low[i] = space.low[i].min(at[i] - size[i] / 2.0);
        space.high[i] = space.high[i].max(at[i] + size[i] / 2.0);
    }
    let mut shapes = vec![];
    let mut spot = [at[0], at[1] + size[1] / 2.0, at[2]];
    let axis = match thing.text("axis") {
        "x" => 0,
        "z" => 2,
        _ => 1,
    };
    match thing.kind.as_str() {
        "line" => {
            let (from, to) = ends(surface, thing)?;
            let long = away(from, to);
            let heads = [thing.text("arrow") == "both", matches!(thing.text("arrow"), "both" | "end")];
            let stop = |yes: bool, field, end, other| if yes { reach(surface, thing, field, end, other) } else { 0.0 };
            let (mut start, mut stop) = (stop(heads[0], "from", from, to), stop(heads[1], "to", to, from));
            if long - start - stop < long * 1e-6 {
                // Two things that touch or overlap leave no room between them.
                (start, stop) = (start.min(long * 0.45), stop.min(long * 0.45));
            }
            let on = |t: f64| std::array::from_fn(|i| from[i] + (to[i] - from[i]) * t / long);
            let points = vec![on(start), on(long - stop)];
            // An axis is named at its tip, unless it points down and the name would cover it. Between two things, the name
            // belongs to what joins them.
            let free = heads[1] && thing.props.get("to").is_some_and(Value::is_array);
            spot = match free {
                true => points[usize::from(to[1] >= from[1])],
                false => middle(points[0], points[1]),
            };
            shapes.push(Shape::Tube { points, thick: rod_width(thing, long), closed: false, heads, fill });
        }
        "path" => {
            let (course, thick) = tube(thing)?;
            let highest = course.into_iter().max_by(|a, b| a[1].total_cmp(&b[1]))?;
            spot = [highest[0], highest[1] + thick / 2.0, highest[2]];
            let points = way(thing)?;
            let closed = is_closed(thing, &points);
            shapes.push(Shape::Tube { points, thick, closed, heads: [false; 2], fill });
        }
        "text" => {}
        kind => {
            let (form, detail) = match kind {
                "ball" => (Form::Ball, 0.0),
                "box" => (Form::Box, 0.0),
                "ring" => (Form::Ring, size[axis]),
                _ => (Form::Cylinder, top(thing)),
            };
            if form == Form::Ring && axis == 1 {
                // In the middle of a flat ring is nothing, or something else.
                spot[2] += (size[2] - detail) / 2.0;
            }
            shapes.push(Shape::Solid { form, center: at, size, axis, detail, fill });
        }
    }
    let lines = match thing.text("text") {
        "" => vec![],
        words => text::wrap(words, LABEL, 260.0),
    };
    let area = Rect::centered([0.0, 0.0], [text::width(lines.first().map_or("", |l| l), LABEL), LABEL.size]);
    if !lines.is_empty() {
        let lift = if thing.kind == "text" { 0.5 } else { 1.0 };
        let mut top = -(lines.len() as f32 * LABEL.size * LEADING + 8.0) * lift;
        if is_solid(thing) && covered(&thing.id, whole, solids) {
            // Something stands where the label would be, so it hangs from the front edge.
            spot = [at[0], at[1] - size[1] / 2.0, at[2] + size[2] / 2.0];
            top = 6.0;
        }
        let paint = match color {
            _ if thing.kind != "text" => "ink".into(),
            color if color == "ink" || color.starts_with('#') => color.to_owned(),
            color => format!("{color}-ink"),
        };
        shapes.push(Shape::text([0.0, top], lines, LABEL, LEADING, paint).centered().with_halo("canvas"));
    }
    let (key, id) = (thing.id.clone(), Some(thing.id.clone()));
    space.spots.push(spot);
    let enter = if matches!(thing.kind.as_str(), "line" | "path") { Enter::Draw } else { Enter::Pop };
    Some(Node {
        key,
        thing: id,
        part: None,
        n: Some(thing.n),
        at: [0.0; 2],
        area,
        drag: false,
        traced: false,
        enter,
        shapes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stage::Stage;

    fn space(things: Value) -> Result<Stage, String> {
        let open = json!({"op": "open", "surface": "s", "module": "space"});
        let edits = [vec![open], things.as_array().unwrap().clone()].concat();
        Stage::default().apply(&edits).map(|a| a.stage)
    }

    fn at(stage: &Stage, id: &str) -> [f64; 3] {
        schema::point(&stage.current().unwrap().thing(id).unwrap().props["at"]).unwrap()
    }

    fn tube(stage: &Stage, id: &str) -> Vec<[f64; 3]> {
        let scene = InSpace.paint(stage.current().unwrap());
        match &scene.nodes.iter().find(|n| n.key == id).unwrap().shapes[0] {
            Shape::Tube { points, .. } => points.clone(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn places_in_words_become_coordinates_in_any_order() {
        let stage = space(json!([
            {"kind": "ball", "id": "lamp", "at": "on table", "size": 1},
            {"kind": "ball", "id": "fly", "at": "between lamp and chair", "size": 0.1},
            {"kind": "box", "id": "table", "at": [0, 1, 0], "size": [4, 2, 2]},
            {"kind": "box", "id": "chair", "at": "in front of #3", "size": 1},
            {"kind": "ball", "id": "core", "at": "inside table", "size": 0.5},
        ]))
        .unwrap();
        assert_eq!(at(&stage, "lamp"), [0.0, 2.5, 0.0]);
        let [x, y, z] = at(&stage, "chair");
        assert!(x == 0.0 && y == 1.0 && z > 1.5, "{z}");
        assert_eq!(at(&stage, "fly"), [0.0, 1.75, z / 2.0]);
        assert_eq!(at(&stage, "core"), [0.0, 1.0, 0.0]);
    }

    #[test]
    fn a_place_that_leads_back_to_itself_is_refused() {
        let error = space(json!([
            {"kind": "ball", "id": "a", "at": "on b"},
            {"kind": "ball", "id": "b", "at": "above a"},
        ]))
        .unwrap_err();
        assert!(error.contains("leads back to itself"), "{error}");
        assert!(space(json!([{"kind": "ball", "id": "a", "at": "near b"}])).unwrap_err().contains("\"on a\""));
        assert!(space(json!([{"kind": "ball", "id": "a", "size": [1, 0, 1]}])).unwrap_err().contains("above 0"));
    }

    #[test]
    fn an_arrow_stops_where_the_thing_begins_and_follows_it() {
        let stage = space(json!([
            {"kind": "ball", "id": "a", "at": [0, 0, 0], "size": 2},
            {"kind": "box", "id": "b", "at": [10, 0, 0], "size": 4},
            {"kind": "line", "id": "ab", "from": "a", "to": "b", "arrow": "end"},
            {"kind": "line", "id": "rod", "from": [0, 0, 0], "to": "b"},
        ]))
        .unwrap();
        assert_eq!(tube(&stage, "ab"), [[0.0, 0.0, 0.0], [8.0, 0.0, 0.0]]);
        assert_eq!(tube(&stage, "rod"), [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]]);
        let stage = stage.apply(&[json!({"op": "set", "id": "b", "at": [0, 10, 0]})]).unwrap().stage;
        assert_eq!(tube(&stage, "ab")[1], [0.0, 8.0, 0.0]);
        // Without its end, a line has nothing to join.
        let stage = stage.apply(&[json!({"op": "remove", "id": "b"})]).unwrap().stage;
        assert_eq!(stage.current().unwrap().things.len(), 1);
    }

    #[test]
    fn an_arrow_reaches_round_and_pointed_things() {
        let tip = |thing: Value, from: Value| {
            let mut thing = thing;
            (thing["id"], thing["at"]) = (json!("it"), json!([0, 0, 0]));
            let stage = space(json!([thing, {"kind": "line", "id": "tip", "from": from, "to": "it", "arrow": "end"}]));
            tube(&stage.unwrap(), "tip")[1]
        };
        let near = |a: Point, b: Point| assert!(away(a, b) < 1e-3, "{a:?} is not {b:?}");
        let cone = json!({"kind": "cylinder", "size": 2, "top": 0});
        near(tip(cone.clone(), json!([-3, 0, 0])), [-0.5, 0.0, 0.0]);
        near(tip(cone.clone(), json!([0, 3, 0])), [0.0, 1.0, 0.0]);
        near(tip(cone, json!([0, -3, 0])), [0.0, -1.0, 0.0]);
        let wide = json!({"kind": "cylinder", "size": 2, "top": 3});
        near(tip(wide, json!([-9, 0, 0])), [-2.0, 0.0, 0.0]);
        // Seen from the corner of its box, it is still round.
        let side = 0.5_f64.sqrt();
        near(tip(json!({"kind": "cylinder", "size": 2}), json!([3, 0, 3])), [side, 0.0, side]);
        near(tip(json!({"kind": "cylinder", "size": 2, "axis": "x"}), json!([0, 3, 3])), [0.0, side, side]);
        near(tip(json!({"kind": "box", "size": 2}), json!([3, 0, 3])), [1.0, 0.0, 1.0]);
        // The tube of a ring is round as well, and through its hole there is only the middle to point at.
        let ring = json!({"kind": "ring", "size": 2, "thick": 1});
        near(tip(ring.clone(), json!([3, 0, 0])), [1.5, 0.0, 0.0]);
        let [x, y, _] = tip(ring.clone(), json!([3, 1, 0]));
        assert!(((x - 1.0).hypot(y) - 0.5).abs() < 1e-3 && x > 1.0, "{x} {y}");
        near(tip(ring, json!([0, 3, 0])), [0.0, 0.5, 0.0]);
    }

    #[test]
    fn the_box_around_the_scene_holds_everything() {
        let stage = space(json!([
            {"kind": "cylinder", "id": "axle", "at": [0, 0, 0], "size": [1, 6, 1], "axis": "x"},
            {"kind": "ring", "id": "tyre", "at": [3, 0, 0], "size": 4, "thick": 1, "axis": "x"},
            {"kind": "path", "id": "p", "points": [[0, 0, 0], [0, 7, 0]], "thick": 0.5},
        ]))
        .unwrap();
        let space = InSpace.paint(stage.current().unwrap()).space.unwrap();
        assert_eq!(space.low, [-3.0, -2.5, -2.5]);
        assert_eq!(space.high, [3.5, 7.25, 2.5]);
        assert_eq!(space.spots.len(), 3);
    }

    #[test]
    fn a_label_makes_way_for_what_stands_on_its_thing() {
        let table = json!({"kind": "box", "id": "table", "text": "Table", "at": [0, 1, 0], "size": [4, 2, 2]});
        let spot = |things: Value| InSpace.paint(space(things).unwrap().current().unwrap()).space.unwrap().spots[0];
        assert_eq!(spot(json!([table])), [0.0, 2.0, 0.0]);
        assert_eq!(spot(json!([table, {"kind": "ball", "id": "a", "at": "on table"}])), [0.0, 0.0, 1.0]);
        let dome = json!({"kind": "ball", "id": "a", "at": "inside table", "size": 9, "glass": "yes"});
        assert_eq!(spot(json!([table, dome])), [0.0, 2.0, 0.0]);
    }

    #[test]
    fn the_name_of_an_arrow_does_not_cover_its_head() {
        let spot = |from: Value, to: Value| {
            let line = json!({"kind": "line", "id": "l", "text": "x", "arrow": "end", "from": from, "to": to});
            InSpace.paint(space(json!([line])).unwrap().current().unwrap()).space.unwrap().spots[0]
        };
        assert_eq!(spot(json!([0, 0, 0]), json!([0, 5, 0])), [0.0, 5.0, 0.0]);
        assert_eq!(spot(json!([0, 0, 0]), json!([5, 0, 0])), [5.0, 0.0, 0.0]);
        assert_eq!(spot(json!([2, 5, 0]), json!([0, 0, 0])), [2.0, 5.0, 0.0]);
    }

    #[test]
    fn a_place_by_a_line_waits_for_both_of_its_ends() {
        let stage = space(json!([
            {"kind": "ball", "id": "m", "at": "inside rod"},
            {"kind": "line", "id": "rod", "from": "a", "to": "b"},
            {"kind": "ball", "id": "a", "at": [10, 0, 0]},
            {"kind": "ball", "id": "b", "at": "right of a"},
        ]))
        .unwrap();
        assert_eq!(at(&stage, "b"), [11.35, 0.0, 0.0]);
        assert_eq!(at(&stage, "m"), [10.675, 0.0, 0.0]);
        let circle = json!([
            {"kind": "line", "id": "rod", "from": [0, 0, 0], "to": "m"},
            {"kind": "ball", "id": "m", "at": "inside rod"},
        ]);
        assert!(space(circle).unwrap_err().contains("leads back to itself"));
    }

    #[test]
    fn what_has_no_place_goes_beside_the_rest_and_can_be_a_neighbour() {
        let stage = space(json!([
            {"kind": "box", "id": "hat", "at": "on new", "size": 1},
            {"kind": "box", "id": "new", "size": 2},
            {"kind": "box", "id": "far", "at": "right of a"},
            {"kind": "box", "id": "a", "at": [0, 1, 0], "size": 2},
        ]))
        .unwrap();
        let far = at(&stage, "far")[0] + 0.5;
        assert!(at(&stage, "new")[0] - 1.0 > far, "it is beyond everything that has a place");
        assert_eq!(at(&stage, "hat"), [at(&stage, "new")[0], 2.5, 0.0]);
    }

    #[test]
    fn places_stay_exact_for_small_things_and_inside_of_what_can_be_drawn() {
        let stage = space(json!([
            {"kind": "box", "id": "a", "at": [0, 0, 0], "size": 0.0001},
            {"kind": "box", "id": "b", "at": "on a", "size": 0.0001},
        ]))
        .unwrap();
        assert_eq!(at(&stage, "b"), [0.0, 0.0001, 0.0]);
        let error = space(json!([
            {"kind": "box", "id": "a", "at": [1_000_000, 0, 0]},
            {"kind": "box", "id": "b", "at": "right of a"},
        ]))
        .unwrap_err();
        assert!(error.contains("`b` would be at") && error.contains("1000000"), "{error}");
    }

    #[test]
    fn a_wide_top_counts_for_what_stands_on_it() {
        let stage = space(json!([
            {"kind": "cylinder", "id": "horn", "at": [0, 0, 0], "size": [2, 1, 2], "axis": "x", "top": 5},
            {"kind": "box", "id": "a", "at": "on horn"},
        ]))
        .unwrap();
        assert_eq!(at(&stage, "a"), [0.0, 5.5, 0.0]);
        let space = InSpace.paint(stage.current().unwrap()).space.unwrap();
        assert_eq!((space.low, space.high), ([-0.5, -5.0, -5.0], [0.5, 6.0, 5.0]));
    }

    #[test]
    fn a_flat_ring_is_named_on_its_rim() {
        let stage = space(json!([{"kind": "ring", "id": "r", "at": [0, 0, 0], "size": 4, "thick": 1}])).unwrap();
        assert_eq!(InSpace.paint(stage.current().unwrap()).space.unwrap().spots, [[0.0, 0.5, 2.0]]);
    }

    #[test]
    fn a_tube_counts_with_its_bends() {
        let stage = space(json!([
            {"kind": "path", "id": "p", "points": [[0, 0, 0], [1, 0, 0], [1, 5, 0]], "thick": 0.1},
        ]))
        .unwrap();
        let space = InSpace.paint(stage.current().unwrap()).space.unwrap();
        assert!(space.low[1] < -0.1 && space.high[0] > 1.1, "{space:?}");
    }

    #[test]
    fn what_would_leave_nothing_to_see_is_refused() {
        let ball = json!({"kind": "ball", "id": "a", "at": [1, 1, 1]});
        for (wrong, says) in [
            (json!({"kind": "ring", "id": "r", "size": 0}), "above 0"),
            (json!({"kind": "ring", "id": "r", "thick": -1}), "above 0"),
            (json!({"kind": "cylinder", "id": "c", "top": -1}), "from 0"),
            (json!({"kind": "line", "id": "l", "from": "a", "to": [1, 1, 1]}), "same place"),
            (json!({"kind": "path", "id": "p", "points": [[1, 1, 1], [1, 1, 1]]}), "two different"),
        ] {
            let error = space(json!([ball, wrong])).unwrap_err();
            assert!(error.contains(says), "{error}");
        }
    }

    #[test]
    fn floating_words_keep_their_colour() {
        for (color, fill) in [("#ff0000", "#ff0000"), ("rose", "rose-ink"), ("ink", "ink")] {
            let stage = space(json!([{"kind": "text", "id": "t", "text": "Hi", "color": color}])).unwrap();
            let scene = InSpace.paint(stage.current().unwrap());
            assert!(serde_json::to_string(&scene).unwrap().contains(&format!("\"fill\":\"{fill}\"")), "{color}");
        }
    }

    #[test]
    fn a_thousand_things_that_lean_on_each_other_are_quick() {
        let row = (0..900).rev().map(|i| match i {
            0 => json!({"kind": "box", "id": "b0", "at": [0, 0, 0]}),
            i => json!({"kind": "box", "id": format!("b{i}"), "at": format!("on b{}", i - 1), "text": "x"}),
        });
        let start = std::time::Instant::now();
        let stage = space(Value::Array(row.collect())).unwrap();
        InSpace.paint(stage.current().unwrap());
        assert_eq!(at(&stage, "b899"), [0.0, 899.0, 0.0]);
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
    }

    #[test]
    fn a_point_that_is_given_twice_counts_once() {
        let path = |closed: &str, points: Value| {
            space(json!([{"kind": "path", "id": "p", "points": points, "closed": closed, "thick": 0.3}]))
        };
        let stage = path("no", json!([[0, 0, 0], [0, 0, 0], [0, 0, 0], [4, 0, 0], [4, 0, 0]])).unwrap();
        assert_eq!(tube(&stage, "p"), [[0.0; 3], [4.0, 0.0, 0.0]]);
        let stage = path("yes", json!([[0, 0, 0], [4, 0, 0], [0, 4, 0], [0, 0, 0]])).unwrap();
        assert_eq!(tube(&stage, "p").len(), 3);
        // There and back is no ring.
        let stage = path("yes", json!([[0, 0, 0], [4, 0, 0], [0, 0, 0]])).unwrap();
        assert_eq!(tube(&stage, "p").len(), 2);
        assert!(path("yes", json!([[1, 1, 1], [1, 1, 1], [1, 1, 1]])).unwrap_err().contains("in the same place"));
    }

    #[test]
    fn an_arrow_from_close_by_shows_its_head() {
        let tip = |from: Value, arrow: &str| {
            let block = json!({"kind": "box", "id": "block", "size": 2, "at": [0, 0, 0]});
            let stage =
                space(json!([block, {"kind": "line", "id": "tip", "from": from, "to": "block", "arrow": arrow}]));
            tube(&stage.unwrap(), "tip")
        };
        assert_eq!(tip(json!([-1.5, 0, 0]), "end")[1], [-1.0, 0.0, 0.0]);
        assert_eq!(tip(json!([-1.5, 0, 0]), "both"), [[-1.5, 0.0, 0.0], [-1.0, 0.0, 0.0]]);
        // However little room there is, the head is in it.
        assert_eq!(tip(json!([-1.1, 0, 0]), "end")[1], [-1.0, 0.0, 0.0]);
        assert_eq!(tip(json!([-1.01, 0, 0]), "end")[1], [-1.0, 0.0, 0.0]);
        // Also in a very small scene.
        let small = space(json!([
            {"kind": "ball", "id": "b", "size": 0.001, "at": [0, 0, 0]},
            {"kind": "line", "id": "tip", "from": [-0.0006, 0, 0], "to": "b", "arrow": "end"},
        ]));
        assert!((tube(&small.unwrap(), "tip")[1][0] + 0.0005).abs() < 1e-9);
        // From inside it cannot stop outside, but it still points the right way.
        let [from, to] = tip(json!([-0.5, 0, 0]), "end")[..] else { panic!() };
        assert!(from[0] < to[0] && to[0] < 0.0);
    }
}
