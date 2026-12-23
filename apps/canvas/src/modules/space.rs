//! Scenes in three dimensions: how things are built and where they are in relation to each other.
//!
//! The assistant composes simple solids. The painter lights them, turns them and keeps their labels readable; it finds
//! the distance from which everything is in view, so coordinates can be in whatever unit suits the subject.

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
        }
        place(surface)
    }

    fn paint(&self, surface: &Surface) -> Scene {
        let mut space = Space {
            low: [f32::MAX; 3],
            high: [f32::MIN; 3],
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
        let nodes = surface.things.iter().filter_map(|thing| painted(surface, thing, &mut space)).collect();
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

fn number(thing: &Thing, field: &str) -> Option<f32> {
    thing.props.get(field)?.as_f64().map(|n| n as f32)
}

fn width(thing: &Thing, or: f32) -> f32 {
    number(thing, "thick").map_or(or, |t| t.clamp(0.001, 1e5))
}

/// The box around a thing: width, height and depth.
fn extent(thing: &Thing) -> [f32; 3] {
    let size = schema::extent(thing.props.get("size")).unwrap_or([1.0; 3]);
    let along = |long: f32, wide: f32| match thing.text("axis") {
        "x" => [long, wide, wide],
        "z" => [wide, wide, long],
        _ => [wide, long, wide],
    };
    match thing.kind.as_str() {
        "cylinder" => along(size[1], size[0]),
        "ring" => along(width(thing, size[0] * 0.04), size[0] + width(thing, size[0] * 0.04)),
        "text" => [0.0; 3],
        _ => size,
    }
}

/// Turns every place in words into coordinates.
fn place(surface: &mut Surface) -> Result<(), String> {
    let placed = |t: &Thing| t.props.get("at").is_some_and(Value::is_array);
    let has_place = |t: &Thing| !matches!(t.kind.as_str(), "line" | "path");
    // Each round settles at least one thing, or explains why it cannot.
    while let Some(waiting) = surface.things.iter().position(|t| has_place(t) && !placed(t)) {
        let ready = surface.things.iter().position(|t| {
            let spot = t.props.get("at").filter(|_| has_place(t) && !placed(t)).and_then(Spot::parse);
            let settled = |id: &str| surface.thing(id).is_none_or(|n| placed(n) || !has_place(n));
            spot.is_some_and(|s| s.neighbours().into_iter().all(settled))
        });
        let unnamed = surface.things.iter().position(|t| has_place(t) && !t.props.contains_key("at"));
        let Some(i) = ready.or(unnamed) else {
            let thing = &surface.things[waiting];
            return Err(format!("the place of `{}` leads back to itself; give one of them [x, y, z]", thing.id));
        };
        let thing = &surface.things[i];
        let own = extent(thing);
        let around = |id: &str| {
            let other = surface.thing(id)?;
            Some((center(surface, other)?, extent(other)))
        };
        let to = match thing.props.get("at").and_then(Spot::parse) {
            Some(Spot::Point(point)) => Some(point),
            Some(Spot::Beside(id, direction)) => around(&id).map(|(at, size)| {
                // Side by side with a little air, but resting when it is `on` something.
                let air =
                    if direction.air { 0.35 * own.iter().chain(&size).fold(0.0, |a: f32, b| a.max(*b)) } else { 0.0 };
                std::array::from_fn(|i| at[i] + direction.way[i] * ((size[i] + own[i]) / 2.0 + air))
            }),
            Some(Spot::Between(a, b)) => around(&a).zip(around(&b)).map(|((a, _), (b, _))| middle(a, b)),
            None => None,
        };
        let to = to.unwrap_or_else(|| {
            let all: Vec<_> = surface.things.iter().filter(|t| placed(t)).filter_map(|t| around(&t.id)).collect();
            let right = all.iter().map(|(at, size)| at[0] + size[0] / 2.0).reduce(f32::max);
            right.map_or([0.0, own[1] / 2.0, 0.0], |right| [right + own[0] * 0.8, all[0].0[1], all[0].0[2]])
        });
        surface.things[i].props.insert("at".into(), json!(to.map(|v| (v * 1000.0).round() / 1000.0)));
    }
    Ok(())
}

fn middle(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| (a[i] + b[i]) / 2.0)
}

fn away(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum::<f32>().sqrt()
}

/// Where a thing is. For a line that is halfway.
fn center(surface: &Surface, thing: &Thing) -> Option<[f32; 3]> {
    match thing.kind.as_str() {
        "line" => ends(surface, thing).map(|(a, b)| middle(a, b)),
        "path" => {
            let points = schema::points(thing.props.get("points")?)?;
            Some(points[points.len() / 2])
        }
        _ => schema::point(thing.props.get("at")?),
    }
}

fn ends(surface: &Surface, thing: &Thing) -> Option<([f32; 3], [f32; 3])> {
    let end = |field: &str| match thing.props.get(field)? {
        Value::String(id) => schema::point(surface.thing(id)?.props.get("at")?),
        point => schema::point(point),
    };
    let ends = (end("from")?, end("to")?);
    (away(ends.0, ends.1) > 1e-4).then_some(ends)
}

/// How far a line has to stop before the middle of what it points at, so that its head can be seen.
fn reach(surface: &Surface, thing: &Thing, field: &str, toward: [f32; 3], from: [f32; 3]) -> f32 {
    let Some(other) = thing.props.get(field).and_then(Value::as_str).and_then(|id| surface.thing(id)) else {
        return 0.0;
    };
    let (size, long) = (extent(other), away(toward, from));
    let way: [f32; 3] = std::array::from_fn(|i| (from[i] - toward[i]).abs() / long);
    if other.kind == "ball" {
        let inverse = (0..3).map(|i| (way[i] * 2.0 / size[i]).powi(2)).sum::<f32>().sqrt();
        return 1.0 / inverse;
    }
    (0..3).filter(|i| way[*i] > 1e-4).map(|i| size[i] / 2.0 / way[i]).fold(f32::MAX, f32::min)
}

/// Whether something stands on the middle of this thing.
fn covered(surface: &Surface, thing: &Thing) -> bool {
    let (Some(at), size) = (center(surface, thing), extent(thing)) else { return false };
    let solid = |t: &&Thing| matches!(t.kind.as_str(), "ball" | "box" | "cylinder");
    solid(&thing)
        && surface.things.iter().filter(solid).filter(|t| t.id != thing.id).any(|other| {
            let Some(there) = center(surface, other) else { return false };
            let (by, top) = (extent(other), at[1] + size[1] / 2.0);
            let over = [0, 2].iter().all(|i| (there[*i] - at[*i]).abs() < by[*i] / 2.0);
            // A cover around the whole thing does not stand on it.
            over && there[1] > top
                && there[1] - by[1] / 2.0 > at[1]
                && there[1] - by[1] / 2.0 < top + size[1].max(by[1])
        })
}

fn painted(surface: &Surface, thing: &Thing, space: &mut Space) -> Option<Node> {
    let color = match thing.text("color") {
        "" if matches!(thing.kind.as_str(), "line" | "text") => "ink",
        "" => "sky",
        color => color,
    };
    let fill = if thing.text("glass") == "yes" { format!("{color}/30") } else { color.to_owned() };
    let at = center(surface, thing)?;
    let size = extent(thing);
    let mut shapes = vec![];
    let mut spot = [at[0], at[1] + size[1] / 2.0, at[2]];
    let mut include = |point: [f32; 3], by: [f32; 3]| {
        for i in 0..3 {
            space.low[i] = space.low[i].min(point[i] - by[i] / 2.0);
            space.high[i] = space.high[i].max(point[i] + by[i] / 2.0);
        }
    };
    let axis = match thing.text("axis") {
        "x" => 0,
        "z" => 2,
        _ => 1,
    };
    match thing.kind.as_str() {
        "line" => {
            let (from, to) = ends(surface, thing)?;
            let long = away(from, to);
            let thick = width(thing, long * 0.018).min(long);
            let heads = [thing.text("arrow") == "both", matches!(thing.text("arrow"), "both" | "end")];
            let stop = |yes: bool, field, end, other| {
                if yes { reach(surface, thing, field, end, other).min(long * 0.45) } else { 0.0 }
            };
            let (start, stop) = (stop(heads[0], "from", from, to), stop(heads[1], "to", to, from));
            let on = |t: f32| std::array::from_fn(|i| from[i] + (to[i] - from[i]) * t / long);
            let points = vec![on(start), on(long - stop)];
            // An axis is named at its tip. Between two things, the name belongs to what joins them.
            let free = heads[1] && thing.props.get("to").is_some_and(Value::is_array);
            spot = if free { points[1] } else { middle(points[0], points[1]) };
            points.iter().for_each(|p| include(*p, [thick; 3]));
            shapes.push(Shape::Tube { points, thick, closed: false, heads, fill });
        }
        "path" => {
            let points = schema::points(thing.props.get("points")?)?;
            let long: f32 = points.windows(2).map(|p| away(p[0], p[1])).sum();
            let thick = width(thing, long * 0.012);
            points.iter().for_each(|p| include(*p, [thick; 3]));
            let highest = points.iter().copied().max_by(|a, b| a[1].total_cmp(&b[1]))?;
            spot = [highest[0], highest[1] + thick / 2.0, highest[2]];
            let closed = thing.text("closed") == "yes";
            shapes.push(Shape::Tube { points, thick, closed, heads: [false; 2], fill });
        }
        "text" => include(at, [0.0; 3]),
        kind => {
            include(at, size);
            let (form, detail) = match kind {
                "ball" => (Form::Ball, 0.0),
                "box" => (Form::Box, 0.0),
                "ring" => (Form::Ring, width(thing, size[(axis + 1) % 3] * 0.04)),
                _ => (Form::Cylinder, number(thing, "top").unwrap_or(1.0).clamp(0.0, 100.0)),
            };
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
        if covered(surface, thing) {
            // Something stands where the label would be, so it hangs from the front edge.
            spot = [at[0], at[1] - size[1] / 2.0, at[2] + size[2] / 2.0];
            top = 6.0;
        }
        let paint = if thing.kind == "text" && color != "ink" && !color.starts_with('#') {
            format!("{color}-ink")
        } else {
            "ink".into()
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

    fn at(stage: &Stage, id: &str) -> [f32; 3] {
        schema::point(&stage.current().unwrap().thing(id).unwrap().props["at"]).unwrap()
    }

    fn tube(stage: &Stage, id: &str) -> Vec<[f32; 3]> {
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
}
