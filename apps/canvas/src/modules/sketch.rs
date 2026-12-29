//! Free drawings, as if by hand: for what a thing looks like, how a room is laid out, or how something works.
//!
//! The assistant gives exact shapes, and they are drawn with a wobbling pen that goes over its lines twice. That looks
//! like a proposal rather than a result, so it invites changes. The wobble depends only on the thing's id, so a shape
//! keeps its character while it is moved and edited.

use serde_json::{Map, Value, json};

use super::{Gesture, Module, picture};
use crate::path::{self, Stroke, line, towards};
use crate::scene::{Enter, Node, Rect, Scene, Shape};
use crate::schema::{Field, Kind, Place, Type};
use crate::stage::{Surface, Thing};
use crate::text::{self, Font, Style};

const LEADING: f32 = 1.15;
const GAP: f32 = 36.0;
/// The room between an arrow and what it connects, and the least length of one.
const CLEAR: f32 = 12.0;
const SHORTEST: f32 = 28.0;
/// The sides a pointer can give a box or an oval: still something to take hold of, and still on one canvas.
const SMALLEST: f32 = 28.0;
const LARGEST: f32 = 4000.0;
/// How big the words in a shape are: the first that fits into the size it was given.
const SIZES: [f32; 8] = [25.0, 22.0, 19.0, 16.0, 14.0, 12.0, 10.5, 9.0];
/// The distance between the lines of a scribbled fill.
const HATCH: f32 = 9.0;
/// What is written under a picture.
const CAPTION: Style = Style { font: Font::Hand, size: 22.0, weight: 400 };

const AT: Field = Field::new("at", Type::Place).about("its centre, [x, y]; or right of, left of, above, below a thing");
const COLOR: Field = Field::new("color", Type::Color);
const FILL: Field = Field::new("fill", Type::Color);
const TEXTURE: Field = Field::new("texture", Type::Choice(&["hatch", "solid"])).about("of the fill, hatch if left out");
const PEN: Field = Field::new("pen", Type::Choice(&["thin", "normal", "thick"]));
const ON: Field = Field::new("on", Type::Ref).about("the thing it is part of; it moves and disappears with it");
const SIZE: Field = Field::new("size", Type::Size).about("[width, height]; fits the text if left out");
const TEXT: Field = Field::new("text", Type::Text);

const KINDS: &[Kind] = &[
    Kind {
        name: "path",
        about: "anything you can draw, as SVG path data",
        fields: &[
            Field::new("d", Type::Outline).required().about("SVG path data in canvas coordinates; it may lift the pen"),
            COLOR,
            FILL,
            TEXTURE,
            PEN,
            Field::new("arrow", Type::Choice(&["none", "end", "both"])),
            ON,
            AT.about("moves its centre; leave out to draw it where `d` says"),
        ],
    },
    Kind { name: "box", about: "a rectangle", fields: &[TEXT, AT, SIZE, COLOR, FILL, TEXTURE, PEN, ON] },
    Kind { name: "oval", about: "a circle or ellipse", fields: &[TEXT, AT, SIZE, COLOR, FILL, TEXTURE, PEN, ON] },
    Kind {
        name: "text",
        about: "handwriting",
        fields: &[
            Field::new("text", Type::Text).required(),
            AT,
            Field::new("height", Type::Number).about("of the letters, 28 if left out"),
            COLOR,
            ON,
        ],
    },
    Kind {
        name: picture::NAME,
        about: picture::ABOUT,
        fields: &[picture::IMAGE, picture::TITLE, picture::SIZE, picture::FIT, AT, ON],
    },
    Kind {
        name: "arrow",
        about: "an arrow between two things, which follows them",
        fields: &[Field::new("from", Type::Ref).required(), Field::new("to", Type::Ref).required(), TEXT, COLOR, PEN],
    },
];

pub struct Sketch;

impl Module for Sketch {
    fn name(&self) -> &'static str {
        "sketch"
    }

    fn purpose(&self) -> &'static str {
        "drawings by hand: what something looks like, floor plans, maps, scenes, how a mechanism works"
    }

    fn kinds(&self) -> &'static [Kind] {
        KINDS
    }

    fn guide(&self) -> &'static str {
        "Draw in a space about 1200 wide and 600 high, x to the right and y down, and use it well. Think of the whole \
         picture first, then draw from back to front with a few confident shapes. Give each object one main thing with an \
         id that names it, and put its details `on` it. Label what is not obvious.\n\
         Example: [{\"op\":\"open\",\"surface\":\"home\",\"module\":\"sketch\",\"title\":\"A house\"},\
         {\"kind\":\"box\",\"id\":\"house\",\"at\":[400,380],\"size\":[300,220],\"fill\":\"amber\"},\
         {\"kind\":\"path\",\"id\":\"roof\",\"on\":\"house\",\"d\":\"M230 270 L400 140 L570 270 Z\",\"fill\":\"coral\"},\
         {\"kind\":\"oval\",\"id\":\"sun\",\"at\":[900,150],\"size\":[120,120],\"color\":\"amber\",\"fill\":\"amber\"},\
         {\"kind\":\"text\",\"id\":\"south\",\"text\":\"south side\",\"at\":\"below sun\"},\
         {\"kind\":\"arrow\",\"id\":\"light\",\"from\":\"sun\",\"to\":\"house\"}]"
    }

    fn tidies(&self) -> bool {
        false
    }

    /// A path is where its data says. Drawn anew, it goes there, wherever else the things around it go.
    fn edited(&self, surface: &mut Surface, id: &str, given: &Map<String, Value>, before: Option<&Thing>) {
        picture::edited(surface, id, given, before);
        if (given.contains_key("d") || given.contains_key("at"))
            // `null` clears where it was, which is just what drawing it anew does.
            && given.get("at").is_none_or(Value::is_null)
            && let Some(thing) = surface.things.iter_mut().find(|t| t.id == id)
            && let Some(own) = extent(thing).1
            // A place that is still a wish comes from an edit just before this one, which may have drawn it anew.
            && (given.contains_key("d")
                || thing.pos.is_some_and(|pos| pos != own)
                || before.and_then(at).is_some())
        {
            thing.props.insert("at".into(), json!(own));
        }
    }

    fn settle(&self, surface: &mut Surface) -> Result<(), String> {
        picture::settle(surface);
        for thing in &surface.things {
            // An edit cannot bring one, but a saved canvas can.
            if thing.kind == "path" && path::parse(thing.text("d")).is_none() {
                return Err(format!("`d` of `{}` is not SVG path data", thing.id));
            }
            for (field, id) in [("from", thing.text("from")), ("to", thing.text("to")), ("on", thing.text("on"))] {
                if surface.thing(id).is_some_and(|t| t.kind == "arrow") {
                    return Err(format!("`{field}` of `{}` cannot be an arrow", thing.id));
                }
            }
            // Following `on` from any thing has to come to an end.
            let mut whole = thing;
            for _ in 0..surface.things.len() {
                let Some(next) = surface.thing(whole.text("on")) else { break };
                whole = next;
            }
            if surface.thing(whole.text("on")).is_some() {
                return Err(format!("`{}` cannot be `on` itself", thing.id));
            }
        }
        place(surface)
    }

    fn paint(&self, surface: &Surface) -> Scene {
        let nodes: Vec<Node> = surface
            .things
            .iter()
            .filter_map(|thing| if thing.kind == "arrow" { arrow(surface, thing) } else { drawn(thing) })
            .collect();
        let areas = nodes.iter().map(|n| Rect::new(n.area.x + n.at[0], n.area.y + n.at[1], n.area.w, n.area.h));
        Scene { bounds: Rect::around(areas).unwrap_or_default(), dots: false, nodes, space: None }
    }

    /// The way is a whole number, so that every part goes exactly as far, also one that is a path. A new size is for
    /// the shapes that have one, and for pictures; what is drawn on them stays as it is.
    fn gesture(&self, surface: &Surface, id: &str, gesture: Gesture) -> Vec<Value> {
        let Some(thing) = surface.thing(id) else { return vec![] };
        match gesture {
            Gesture::Move(to) => {
                let Some(from) = thing.pos else { return vec![] };
                let to = [0, 1].map(|i| from[i] + (to[i] - from[i]).round());
                vec![json!({"op": "set", "id": id, "at": to})]
            }
            Gesture::Resize(size) if sized(thing) => {
                // A side that is already thinner than a pointer may make one, such as a line of a plan, may stay so.
                let now = extent(thing).0.map(f32::round);
                let size = [0, 1].map(|i| size[i].round().clamp(SMALLEST.min(now[i]), LARGEST));
                vec![super::sized(thing, now, size)]
            }
            // A picture keeps its shape, and the title under it is no part of its size.
            Gesture::Resize(size) if picture::is(thing) => {
                let now = picture::frame(thing).map(f32::round);
                vec![super::sized(thing, now, picture::pulled(thing, size, SMALLEST, LARGEST))]
            }
            Gesture::Resize(_) => vec![],
        }
    }

    fn handle(&self, _surface: &Surface, thing: &Thing) -> Option<&'static str> {
        (sized(thing) || picture::is(thing)).then_some("size")
    }
}

/// Whether a shape has a width and a height that can be given.
fn sized(thing: &Thing) -> bool {
    matches!(thing.kind.as_str(), "box" | "oval")
}

/// Gives every shape its centre. Parts follow what they are on, unless the same batch places them.
fn place(surface: &mut Surface) -> Result<(), String> {
    // What a file says about where a path is counts less than its data.
    for thing in surface.things.iter_mut().filter(|t| t.kind == "path" && at(t).is_none()) {
        thing.pos = extent(thing).1;
    }
    let wish = |t: &Thing| t.props.get("at").and_then(Place::parse);
    let placed: Vec<String> = surface.things.iter().filter(|t| at(t).is_some()).map(|t| t.id.clone()).collect();
    loop {
        // Whether a thing is where it stays: nothing moves it any more, neither itself nor what it is part of.
        let settled = |id: &str| {
            let mut next = surface.thing(id);
            while let Some(thing) = next {
                if thing.pos.is_none() && thing.id == id || thing.pos.is_some() && at(thing).is_some() {
                    return false;
                }
                next = surface.thing(thing.text("on")).filter(|_| !placed.contains(&thing.id));
            }
            true
        };
        let ready = |t: &Thing| wish(t).is_some_and(|p| p.neighbours().into_iter().all(|id| id != t.id && settled(id)));
        let waiting = |t: &Thing| t.kind != "arrow" && t.pos.is_none() && at(t).is_none();
        let next = surface.things.iter().position(ready).or_else(|| surface.things.iter().position(waiting));
        let Some(i) = next else { break };
        let place = surface.things[i].props.shift_remove("at").as_ref().and_then(Place::parse);
        let thing = &surface.things[i];
        let ([w, h], own) = extent(thing);
        let around = |id: &str| {
            let neighbour = surface.thing(id)?;
            Some(Rect::centered(neighbour.pos?, extent(neighbour).0))
        };
        let to = match place {
            Some(Place::Point(point)) => Some(point),
            Some(Place::Beside(id, [dx, dy])) => around(&id).map(|r| {
                let [x, y] = r.center();
                [x + dx * ((r.w + w) / 2.0 + GAP), y + dy * ((r.h + h) / 2.0 + GAP)]
            }),
            Some(Place::Between(a, b)) => around(&a).zip(around(&b)).map(|(a, b)| towards(a.center(), b.center(), 0.5)),
            None => None,
        };
        let to = to.or(own).unwrap_or_else(|| {
            let all = surface.things.iter().filter_map(|t| Some(Rect::centered(t.pos?, extent(t).0)));
            Rect::around(all).map_or([600.0, 300.0], |r| [r.right() + GAP + w / 2.0, r.center()[1]])
        });
        let id = thing.id.clone();
        if let Some(from) = thing.pos {
            carry(surface, &id, [to[0] - from[0], to[1] - from[1]], &placed)?;
        }
        go(&mut surface.things[i], to)?;
    }
    if let Some(thing) = surface.things.iter().find(|t| at(t).is_some()) {
        let arrow = |id: &&str| surface.thing(id).is_some_and(|t| t.kind == "arrow");
        let place = wish(thing);
        let neighbours = place.iter().flat_map(Place::neighbours);
        return Err(match neighbours.into_iter().find(arrow) {
            Some(id) => {
                format!("`{}` cannot be placed by `{id}`, which is an arrow; place it by what it points to", thing.id)
            }
            None => format!("the place of `{}` depends on itself; give it a point, [x, y]", thing.id),
        });
    }
    Ok(())
}

/// Moves one thing. For a path that means other coordinates, so the assistant always reads where it really is.
fn go(thing: &mut Thing, to: [f32; 2]) -> Result<(), String> {
    let too_far = || format!("`{}` would be too far away; keep everything within 100000 of [0, 0]", thing.id);
    if to.iter().any(|v| v.abs() > path::FARTHEST) {
        return Err(too_far());
    }
    let mut to = to;
    if let ("path", Some(from)) = (thing.kind.as_str(), extent(thing).1)
        && from != to
    {
        let data = path::moved(thing.text("d"), [to[0] - from[0], to[1] - from[1]]);
        let data = data.filter(|data| path::parse(data).is_some()).ok_or_else(too_far)?;
        thing.props.insert("d".into(), data.into());
        to = extent(thing).1.unwrap_or(to);
    }
    thing.pos = Some(to);
    Ok(())
}

fn at(thing: &Thing) -> Option<&Value> {
    thing.props.get("at")
}

/// Moves everything that is part of a thing, except for what has a place of its own.
fn carry(surface: &mut Surface, id: &str, by: [f32; 2], placed: &[String]) -> Result<(), String> {
    let parts = surface.things.iter().filter(|t| t.text("on") == id && !placed.contains(&t.id));
    let parts: Vec<String> = parts.map(|t| t.id.clone()).collect();
    for part in parts {
        if let Some(thing) = surface.things.iter_mut().find(|t| t.id == part)
            && let Some([x, y]) = thing.pos
        {
            go(thing, [x + by[0], y + by[1]])?;
        }
        carry(surface, &part, by, placed)?;
    }
    Ok(())
}

/// The size of a shape, and the centre it has by itself.
fn extent(thing: &Thing) -> ([f32; 2], Option<[f32; 2]>) {
    match thing.kind.as_str() {
        "path" => {
            let around = bounds(&path::parse(thing.text("d")).unwrap_or_default());
            ([around.w, around.h], Some(around.center()))
        }
        "text" => (written(thing).1, None),
        picture::NAME => (picture::layout(thing, CAPTION, LEADING).size, None),
        _ => match thing.props.get("size").and_then(Value::as_array).map(Vec::as_slice) {
            Some([w, h]) => ([w, h].map(|v| v.as_f64().unwrap_or_default() as f32), None),
            _ => {
                let [w, h] = written(thing).1;
                // An ellipse around a text has to be wider than the text.
                let roomy = if thing.kind == "oval" { 1.35 } else { 1.0 };
                ([(w * roomy + 52.0).max(90.0), (h * roomy + 40.0).max(70.0)], None)
            }
        },
    }
}

fn bounds(strokes: &[Stroke]) -> Rect {
    let points = strokes.iter().flat_map(|s| path::flat(&s.points));
    Rect::around(points.map(|[x, y]| Rect::new(x, y, 0.0, 0.0))).unwrap_or_default()
}

/// The lines of a text and the room they take.
fn written(thing: &Thing) -> (Vec<String>, [f32; 2], Style) {
    let size = thing.props.get("height").and_then(Value::as_f64).map_or(28.0, |h| h.clamp(12.0, 160.0) as f32);
    let size = if thing.kind == "text" { size } else { SIZES[0] };
    let mut style = Style { font: Font::Hand, size, weight: 400 };
    let words = thing.text("text");
    let given = thing.props.get("size").and_then(|size| Some([size[0].as_f64()? as f32, size[1].as_f64()? as f32]));
    let widest = match (thing.kind.as_str(), given) {
        ("text", _) => (size * 12.0).max(520.0),
        // An ellipse has less room above and below its middle.
        ("oval", Some([wide, _])) => wide * 0.75,
        (_, Some([wide, _])) => wide - (wide / 5.0).min(24.0),
        _ => 300.0,
    };
    if let ("box" | "oval", Some([_, high])) = (thing.kind.as_str(), given) {
        // Smaller letters are better than words that are cut in two or stick out.
        let fits = |size: &f32| {
            let style = Style { size: *size, ..style };
            words.split_whitespace().all(|word| text::width(word, style) <= widest)
                && text::wrap(words, style, widest).len() as f32 * size * LEADING <= high
        };
        style.size = SIZES.into_iter().find(fits).unwrap_or(SIZES[SIZES.len() - 1]);
    }
    let size = style.size;
    let mut lines = if words.trim().is_empty() { vec![] } else { text::wrap(words, style, widest) };
    // What does not fit even in the smallest letters is cut off, and if there is no room for a sign of that, it is left out.
    if let ("box" | "oval", Some([_, high])) = (thing.kind.as_str(), given) {
        let most = (high / (size * LEADING)) as usize;
        if lines.len() > most {
            lines.truncate(most);
            if let Some(last) = lines.last_mut() {
                *last = text::clip(&format!("{last} …"), style, widest).replace(" …", "…");
            }
        }
        for line in &mut lines {
            // Not even one letter may fit.
            if text::width(line, style) > widest {
                *line = "…".into();
            }
        }
        if lines.iter().any(|line| text::width(line, style) > widest) {
            lines.clear();
        }
    }
    let wide = lines.iter().map(|l| text::width(l, style)).fold(0.0, f32::max);
    let high = lines.len() as f32 * size * LEADING;
    (lines, [wide, high], style)
}

fn ink(thing: &Thing) -> String {
    match thing.text("color") {
        "" | "ink" => "ink".into(),
        color if color.starts_with('#') => color.into(),
        color => format!("{color}-ink"),
    }
}

fn pen(thing: &Thing) -> f32 {
    match thing.text("pen") {
        "thin" => 1.5,
        "thick" => 5.5,
        _ => 2.6,
    }
}

fn drawn(thing: &Thing) -> Option<Node> {
    let center = thing.pos?;
    let (size, own) = extent(thing);
    let area = Rect::centered([0.0, 0.0], size);
    if picture::is(thing) {
        // Nothing lies under it: where a picture is transparent, the drawing behind it shows.
        let shapes = picture::shapes(thing, CAPTION, LEADING, None, "ink");
        return Some(node(thing, center, area, true, Enter::Fade, shapes));
    }
    let strokes = match thing.kind.as_str() {
        "path" => {
            let [x, y] = own?;
            let mut strokes = path::parse(thing.text("d"))?;
            strokes.iter_mut().flat_map(|s| &mut s.points).for_each(|p| *p = [p[0] - x, p[1] - y]);
            strokes
        }
        "box" => vec![rectangle(area)],
        "oval" => vec![ellipse(area)],
        _ => vec![],
    };
    let mut hand = Hand::new(&thing.id);
    let mut shapes = Vec::new();
    let fill = thing.text("fill");
    if !fill.is_empty() {
        let outlines: Vec<Vec<[f32; 2]>> = strokes.iter().map(|s| path::flat(&s.points)).collect();
        // A scribble hides what is behind it as well, or the picture would lose its depth.
        let solid = thing.text("texture") == "solid";
        let ground = if solid { fill } else { "canvas" };
        let whole = strokes.iter().map(|s| s.points.clone()).collect();
        shapes.push(Shape::Blob { outlines: whole, fill: ground.to_owned() });
        if !solid {
            let lines = hand.scribble(&outlines).into_iter();
            shapes.extend(lines.map(|points| stroke(points, &format!("{fill}/75"), 2.2)));
        }
    }
    let color = ink(thing);
    let ends = thing.text("arrow");
    for (i, s) in strokes.iter().enumerate() {
        let mut curve = stroke(hand.trace(s), &color, pen(thing));
        if let Shape::Curve { heads, .. } = &mut curve {
            *heads = [ends == "both" && i == 0, matches!(ends, "both" | "end") && i + 1 == strokes.len()];
        }
        shapes.push(curve);
        // The second time over makes it look drawn. A thick pen covers its own tracks.
        if pen(thing) < 5.0 {
            shapes.push(stroke(hand.trace(s), &format!("{color}/70"), pen(thing) * 0.7));
        }
    }
    let (lines, [_, high], style) = written(thing);
    if !lines.is_empty() {
        let mut text =
            Shape::text([0.0, -high / 2.0], lines, style, LEADING, if thing.kind == "text" { &color } else { "ink" })
                .centered();
        if !fill.is_empty() {
            // Words on a scribble need a quiet ground.
            text = text.with_halo("canvas");
        }
        shapes.push(text);
    }
    let enter = if thing.kind == "text" { Enter::Fade } else { Enter::Draw };
    Some(node(thing, center, area, true, enter, shapes))
}

fn node(thing: &Thing, at: [f32; 2], area: Rect, drag: bool, enter: Enter, shapes: Vec<Shape>) -> Node {
    let id = thing.id.clone();
    Node {
        key: id.clone(),
        thing: Some(id),
        part: None,
        n: Some(thing.n),
        at,
        area,
        traced: thing.kind != "text" && !picture::is(thing),
        drag,
        enter,
        shapes,
    }
}

fn stroke(points: Vec<[f32; 2]>, color: &str, width: f32) -> Shape {
    Shape::Curve { points, stroke: color.to_owned(), width, dashed: false, heads: [false; 2] }
}

fn arrow(surface: &Surface, thing: &Thing) -> Option<Node> {
    let end = |field: &str| {
        let thing = surface.thing(thing.text(field))?;
        Some((Rect::centered(thing.pos?, extent(thing).0), thing.kind == "oval"))
    };
    let ((from, from_round), (to, to_round)) = (end("from")?, end("to")?);
    let (a, mut b) = (from.center(), to.center());
    if a == b {
        // There is no way from one to the other, but the arrow has to be somewhere.
        b[0] += 1.0;
    }
    let far = (b[0] - a[0]).hypot(b[1] - a[1]);
    // How far it is from the centre to the border on the line between the centres.
    let border = |r: Rect, round: bool| {
        let (x, y) = (((b[0] - a[0]) / (r.w / 2.0)).abs(), ((b[1] - a[1]) / (r.h / 2.0)).abs());
        let away = if round { x.hypot(y) } else { x.max(y) };
        far * if away > 1.0 { 1.0 / away } else { 0.45 }
    };
    let (mut first, mut last) = (border(from, from_round) + CLEAR, far - border(to, to_round) - CLEAR);
    if last - first < SHORTEST {
        // Between neighbours it reaches over their borders, so that it can be seen and points the right way.
        let middle = (first + last) / 2.0;
        (first, last) = (middle - SHORTEST / 2.0, middle + SHORTEST / 2.0);
    }
    let (start, end) = (towards(a, b, first / far), towards(a, b, last / far));
    let mut hand = Hand::new(&thing.id);
    let bow = [end[1] - start[1], start[0] - end[0]].map(|v| v * (0.06 + 0.06 * hand.next()));
    let bent = |t: f32| {
        let [x, y] = towards(start, end, t);
        [x + bow[0], y + bow[1]]
    };
    let middle = towards(bent(0.5), towards(start, end, 0.5), 0.25);
    let local = |p: [f32; 2]| [p[0] - middle[0], p[1] - middle[1]];
    let points = [start, bent(0.33), bent(0.67), end].map(local).to_vec();
    let color = ink(thing);
    let mut shapes = vec![stroke(points, &color, pen(thing))];
    if let Shape::Curve { heads, .. } = &mut shapes[0] {
        heads[1] = true;
    }
    let (lines, [wide, high], style) = written(thing);
    let area = Rect::centered([0.0, 0.0], [wide.max(44.0), high.max(34.0)]);
    if !lines.is_empty() {
        let text = Shape::text([0.0, -high / 2.0], lines, style, LEADING, color).centered();
        shapes.push(text.with_halo("canvas"));
    }
    Some(node(thing, middle, area, false, Enter::Draw, shapes))
}

fn rectangle(r: Rect) -> Stroke {
    let corners = [[r.x, r.y], [r.right(), r.y], [r.right(), r.bottom()], [r.x, r.bottom()], [r.x, r.y]];
    let mut points = vec![corners[0]];
    corners.windows(2).for_each(|w| points.extend(line(w[0], w[1])));
    Stroke { points, closed: true }
}

fn ellipse(r: Rect) -> Stroke {
    let ([x, y], [a, b]) = (r.center(), [r.w / 2.0, r.h / 2.0]);
    let k = 0.5523;
    let on = |dx: f32, dy: f32| [x + a * dx, y + b * dy];
    let points = vec![
        on(0.0, -1.0),
        on(k, -1.0),
        on(1.0, -k),
        on(1.0, 0.0),
        on(1.0, k),
        on(k, 1.0),
        on(0.0, 1.0),
        on(-k, 1.0),
        on(-1.0, k),
        on(-1.0, 0.0),
        on(-1.0, -k),
        on(-k, -1.0),
        on(0.0, -1.0),
    ];
    Stroke { points, closed: true }
}

/// A hand that wobbles, always in the same way for the same thing.
struct Hand(u32);

impl Hand {
    fn new(id: &str) -> Self {
        Self(id.bytes().fold(0x811c_9dc5, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193)) | 1)
    }

    /// Between 0 and 1.
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }

    fn near(&mut self, [x, y]: [f32; 2], by: f32) -> [f32; 2] {
        [x + (self.next() * 2.0 - 1.0) * by, y + (self.next() * 2.0 - 1.0) * by]
    }

    /// Draws along a stroke. Long segments wobble more than short ones, and corners are missed a little.
    fn trace(&mut self, stroke: &Stroke) -> Vec<[f32; 2]> {
        let first = self.near(stroke.points[0], 1.0);
        let mut points = vec![first];
        let mut at = stroke.points[0];
        for piece in stroke.points[1..].as_chunks::<3>().0 {
            let length = (piece[2][0] - at[0]).hypot(piece[2][1] - at[1]);
            let (loose, tight) = ((length * 0.018).clamp(0.3, 3.2), (length * 0.012).clamp(0.2, 1.6));
            points.extend([self.near(piece[0], loose), self.near(piece[1], loose), self.near(piece[2], tight)]);
            at = piece[2];
        }
        points
    }

    /// Fills outlines with a zigzag at an angle, lifting the pen where the shape has a hole or a bay.
    fn scribble(&mut self, outlines: &[Vec<[f32; 2]>]) -> Vec<Vec<[f32; 2]>> {
        let (sin, cos) = (-0.72f32 + self.next() * 0.1).sin_cos();
        let turned = |[x, y]: [f32; 2]| [x * cos + y * sin, y * cos - x * sin];
        let back = |[x, y]: [f32; 2]| [x * cos - y * sin, y * cos + x * sin];
        let mut edges: Vec<[[f32; 2]; 2]> = Vec::new();
        for outline in outlines {
            let next = outline.iter().skip(1).chain(outline.first());
            edges.extend(outline.iter().zip(next).map(|(a, b)| [turned(*a), turned(*b)]));
        }
        let (low, high) = edges.iter().flatten().fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p[1]), h.max(p[1])));
        let gap = HATCH.max((high - low) / 160.0);
        let mut chains: Vec<(Vec<[f32; 2]>, [f32; 2], usize)> = Vec::new();
        let mut row = 0;
        loop {
            let y = low + gap * (row as f32 + 0.6);
            if y >= high {
                break;
            }
            let crossing = edges.iter().filter(|[a, b]| (a[1] <= y) != (b[1] <= y));
            let mut crossings: Vec<f32> =
                crossing.map(|[a, b]| a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0])).collect();
            crossings.sort_by(f32::total_cmp);
            for pair in crossings.as_chunks::<2>().0 {
                let inset = 2.0f32.min((pair[1] - pair[0]) / 3.0);
                let (left, right) = (pair[0] + inset, pair[1] - inset);
                let joins = |(_, last, at): &&mut (Vec<_>, [f32; 2], usize)| {
                    *at + 1 == row
                        && left < last[1]
                        && right > last[0]
                        && (left - last[0]).abs() + (right - last[1]).abs() < 90.0
                };
                let mut ends = [self.near(back([left, y]), 1.4), self.near(back([right, y]), 1.4)];
                if row % 2 == 1 {
                    ends.reverse();
                }
                match chains.iter_mut().find(joins) {
                    Some((points, last, at)) => {
                        let from = points[points.len() - 1];
                        points.extend(line(from, ends[0]));
                        points.extend(line(ends[0], ends[1]));
                        (*last, *at) = ([left, right], row);
                    }
                    None => {
                        let mut points = vec![ends[0]];
                        points.extend(line(ends[0], ends[1]));
                        chains.push((points, [left, right], row));
                    }
                }
            }
            row += 1;
        }
        chains.into_iter().map(|(points, ..)| points).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stage::{Stage, tests::stage};

    fn sketch(things: Value) -> Stage {
        let open = json!({"op": "open", "surface": "s", "module": "sketch"});
        stage(Value::Array([vec![open], things.as_array().unwrap().clone()].concat()))
    }

    fn pos(stage: &Stage, id: &str) -> [f32; 2] {
        stage.current().unwrap().thing(id).unwrap().pos.unwrap()
    }

    fn node(stage: &Stage, id: &str) -> Node {
        Sketch.paint(stage.current().unwrap()).nodes.into_iter().find(|n| n.key == id).unwrap()
    }

    fn house() -> Stage {
        sketch(json!([
            {"kind": "box", "id": "house", "at": [400, 380], "size": [300, 220]},
            {"kind": "path", "id": "roof", "on": "house", "d": "M230 270 L400 140 L570 270 Z", "fill": "coral"},
            {"kind": "oval", "id": "knob", "on": "roof", "at": [400, 200], "size": [10, 10]},
            {"kind": "text", "id": "name", "text": "home", "at": "below house"},
            {"kind": "arrow", "id": "a", "from": "name", "to": "house"},
        ]))
    }

    #[test]
    fn a_path_is_drawn_where_its_data_says() {
        assert_eq!(pos(&house(), "roof"), [400.0, 205.0]);
        let node = node(&house(), "roof");
        assert_eq!([node.area.w, node.area.h], [340.0, 130.0]);
    }

    #[test]
    fn parts_move_with_what_they_are_on() {
        let moved = house().apply(&[json!({"op": "set", "id": "house", "at": [500, 400]})]).unwrap().stage;
        assert_eq!([pos(&moved, "roof"), pos(&moved, "knob")], [[500.0, 225.0], [500.0, 220.0]]);
        assert_eq!(pos(&moved, "name"), pos(&house(), "name"));
        let gone = moved.apply(&[json!({"op": "remove", "id": "house"})]).unwrap().stage;
        let left: Vec<_> = gone.current().unwrap().things.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(left, ["name"]);
    }

    #[test]
    fn a_path_that_is_drawn_anew_is_where_its_new_data_says() {
        let moved = house().apply(&[json!({"op": "set", "id": "house", "at": [500, 400]})]).unwrap().stage;
        let data = |stage: &Stage| stage.current().unwrap().thing("roof").unwrap().text("d").to_owned();
        assert_eq!(data(&moved), "M 330 290L 500 160L 670 290Z");
        let anew = moved.apply(&[json!({"op": "set", "id": "roof", "d": "M0 0 L10 0 L10 20 Z"})]).unwrap().stage;
        assert_eq!(pos(&anew, "roof"), [5.0, 10.0]);
    }

    #[test]
    fn a_path_drawn_anew_goes_once_and_takes_its_parts_along() {
        let anew = json!({"op": "set", "id": "roof", "d": "M330 290 L500 160 L670 290 Z"});
        let house_goes = json!({"op": "set", "id": "house", "at": [500, 400]});
        // The knob is on the roof and goes as far as the roof does, whatever the house does.
        for edits in [vec![anew.clone()], vec![anew.clone(), house_goes.clone()], vec![house_goes.clone(), anew]] {
            let moved = house().apply(&edits).unwrap().stage;
            assert_eq!([pos(&moved, "roof"), pos(&moved, "knob")], [[500.0, 225.0], [500.0, 220.0]]);
        }
        let flag = json!({"kind": "path", "id": "flag", "on": "house", "d": "M500 100 L540 110 L500 120 Z"});
        let house_at = house_goes.clone();
        for edits in [vec![flag.clone(), house_goes.clone()], vec![house_goes, flag]] {
            assert_eq!(pos(&house().apply(&edits).unwrap().stage, "flag"), [520.0, 110.0]);
        }
        // Also if the new shape has its centre just where the old one had it.
        let same = json!({"op": "set", "id": "roof", "d": "M300 255 L400 155 L500 255 Z"});
        for mut edits in [vec![same.clone(), house_at.clone()], vec![house_at, same]] {
            for op in ["set", "put", "clear"] {
                for edit in edits.iter_mut().filter(|edit| edit["id"] == "roof") {
                    edit["op"] = json!(if op == "put" { "put" } else { "set" });
                    edit["kind"] = if op == "put" { json!("path") } else { Value::Null };
                    edit["on"] = json!("house");
                }
                edits.iter_mut().for_each(|edit| {
                    edit.as_object_mut().unwrap().retain(|_, value| !value.is_null());
                    if op == "clear" && edit["id"] == "roof" {
                        edit["at"] = Value::Null;
                    }
                });
                let moved = house().apply(&edits).unwrap().stage;
                assert_eq!([pos(&moved, "roof"), pos(&moved, "knob")], [[400.0, 205.0], [400.0, 200.0]]);
            }
        }
        let both = json!({"op": "set", "id": "roof", "d": "M0 0 L10 0 L10 20 Z", "at": [410, 215]});
        let moved = house().apply(&[both]).unwrap().stage;
        assert_eq!([pos(&moved, "roof"), pos(&moved, "knob")], [[410.0, 215.0], [410.0, 210.0]]);
        // The place can also be cleared by an edit of its own.
        let drawn = json!({"op": "set", "id": "roof", "d": "M0 0 L10 0 L10 20 Z"});
        let cleared = json!({"op": "set", "id": "roof", "at": null});
        let moved = house().apply(&[drawn, cleared.clone()]).unwrap().stage;
        assert_eq!([pos(&moved, "roof"), pos(&moved, "knob")], [[5.0, 10.0], [5.0, 5.0]]);
        // Also if its new centre is the old one, and it still stays where it was drawn.
        let same = json!({"op": "set", "id": "roof", "d": "M300 255 L400 155 L500 255 Z"});
        let goes = json!({"op": "set", "id": "house", "at": [500, 400]});
        let moved = house().apply(&[same, cleared.clone(), goes]).unwrap().stage;
        assert_eq!([pos(&moved, "roof"), pos(&moved, "knob")], [[400.0, 205.0], [400.0, 200.0]]);
        // Or if it was first put somewhere, however that is written.
        for place in [json!([400, 205]), json!([400.0, 205.0]), json!([700, 100])] {
            let same = json!({"op": "set", "id": "roof", "d": "M300 255 L400 155 L500 255 Z", "at": place});
            let goes = json!({"op": "set", "id": "house", "at": [500, 400]});
            let moved = house().apply(&[same, cleared.clone(), goes]).unwrap().stage;
            assert_eq!([pos(&moved, "roof"), pos(&moved, "knob")], [[400.0, 205.0], [400.0, 200.0]]);
        }
        // By itself that says nothing about a path, which still goes with the house.
        let goes = json!({"op": "set", "id": "house", "at": [500, 400]});
        let moved = house().apply(&[cleared, goes]).unwrap().stage;
        assert_eq!(pos(&moved, "roof")[0] - pos(&house(), "roof")[0], 500.0 - pos(&house(), "house")[0]);
    }

    #[test]
    fn a_drag_takes_every_part_exactly_as_far() {
        let stage = house();
        let edits = Sketch.gesture(stage.current().unwrap(), "house", Gesture::Move([433.337, 391.518]));
        let moved = stage.apply(&edits).unwrap().stage;
        for id in ["house", "roof", "knob"] {
            let (before, after) = (pos(&stage, id), pos(&moved, id));
            assert_eq!([after[0] - before[0], after[1] - before[1]], [33.0, 12.0], "{id}");
        }
    }

    #[test]
    fn a_saved_path_that_cannot_be_drawn_is_refused() {
        let saved = serde_json::to_string(&house()).unwrap();
        assert_eq!(Stage::load(&saved).unwrap(), house());
        let broken = saved.replace("M230 270 L400 140 L570 270 Z", "circle");
        assert_ne!(broken, saved);
        assert!(Stage::load(&broken).unwrap_err().contains("`d` of `roof` is not SVG path data"));
    }

    #[test]
    fn a_thing_looks_the_same_after_it_moved() {
        let moved = house().apply(&[json!({"op": "set", "id": "roof", "at": [100, 100]})]).unwrap().stage;
        let points = |stage: &Stage| -> Vec<[f32; 2]> {
            let shapes = node(stage, "roof").shapes.into_iter();
            shapes.flat_map(|s| if let Shape::Curve { points, .. } = s { points } else { vec![] }).collect()
        };
        let (before, after) = (points(&house()), points(&moved));
        assert!(before.len() == after.len() && before.len() > 20);
        assert!(before.iter().zip(&after).all(|(a, b)| (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01));
    }

    #[test]
    fn a_scribble_stays_inside_and_leaves_holes_free() {
        let ring = path::parse("M0 0 H200 V200 H0 Z M60 60 H140 V140 H60 Z").unwrap();
        let outlines: Vec<_> = ring.iter().map(|s| path::flat(&s.points)).collect();
        let chains = Hand::new("x").scribble(&outlines);
        assert!(chains.len() > 1);
        for [x, y] in chains.iter().flat_map(|c| path::flat(c)) {
            assert!((-3.0..203.0).contains(&x) && (-3.0..203.0).contains(&y), "{x} {y}");
        }
        // Lines between turning points may not cross the hole.
        let inside = |p: &[f32; 2]| p.iter().all(|v| (75.0..125.0).contains(v));
        assert!(!chains.iter().flat_map(|c| path::flat(c)).any(|p| inside(&p)));
    }

    #[test]
    fn an_arrow_runs_from_border_to_border() {
        let stage = sketch(json!([
            {"kind": "box", "id": "a", "at": [0, 0], "size": [100, 100]},
            {"kind": "box", "id": "b", "at": [400, 0], "size": [100, 100]},
            {"kind": "arrow", "id": "ab", "from": "a", "to": "b", "text": "so"},
        ]));
        let node = node(&stage, "ab");
        let Shape::Curve { points, .. } = &node.shapes[0] else { panic!("no line") };
        assert!((points[0][0] + node.at[0] - 62.0).abs() < 0.1 && (points[3][0] + node.at[0] - 338.0).abs() < 0.1);
    }

    #[test]
    fn an_arrow_between_neighbours_points_the_right_way() {
        for (x, w) in [(110, 100), (101, 100), (40, 100), (30, 20), (0, 20)] {
            let stage = sketch(json!([
                {"kind": "box", "id": "a", "at": [0, 0], "size": [100, 100]},
                {"kind": "box", "id": "b", "at": [x, 0], "size": [w, w]},
                {"kind": "arrow", "id": "ab", "from": "a", "to": "b"},
            ]));
            let node = node(&stage, "ab");
            let Shape::Curve { points, .. } = &node.shapes[0] else { panic!("no line") };
            assert!((points[3][0] - points[0][0] - 28.0).abs() < 0.1, "{x}: {points:?}");
        }
    }

    #[test]
    fn places_count_in_any_order() {
        // The part is older than what it is on.
        let stage = sketch(json!([
            {"kind": "box", "id": "part", "at": [0, 10], "size": [10, 10]},
            {"kind": "box", "id": "knob", "at": [0, 12], "size": [2, 2], "on": "part"},
            {"kind": "box", "id": "other", "at": [5, 10], "size": [10, 10]},
            {"kind": "box", "id": "whole", "at": [0, 0], "size": [100, 100]},
            {"op": "set", "id": "part", "on": "whole"},
            {"op": "set", "id": "other", "on": "whole"},
        ]));
        let mut edits = [
            json!({"op": "set", "id": "whole", "at": [100, 0]}),
            json!({"op": "set", "id": "part", "at": [100, 20]}),
            json!({"kind": "text", "id": "label", "text": "x", "at": "below other"}),
        ];
        for _ in 0..2 {
            let moved = stage.apply(&edits).unwrap().stage;
            assert_eq!(
                ["whole", "part", "knob", "other"].map(|id| pos(&moved, id)),
                [[100.0, 0.0], [100.0, 20.0], [100.0, 22.0], [105.0, 10.0]]
            );
            assert_eq!(pos(&moved, "label")[0], 105.0);
            edits.reverse();
        }
        // What is new does not carry anything yet, so it can go by its own parts.
        let house = sketch(json!([
            {"kind": "path", "id": "roof", "on": "house", "d": "M0 0 H100 L50 -50 Z"},
            {"kind": "box", "id": "house", "size": [100, 100], "at": "below roof"},
        ]));
        assert_eq!([pos(&house, "roof"), pos(&house, "house")], [[50.0, -25.0], [50.0, 86.0]]);
    }

    #[test]
    fn a_place_that_cannot_be_is_refused() {
        let refused = |edits: Value| house().apply(edits.as_array().unwrap()).unwrap_err();
        for edits in [
            json!([{"op": "set", "id": "house", "at": "above house"}]),
            json!([{"op": "set", "id": "house", "at": "above name"}, {"op": "set", "id": "name", "at": "above house"}]),
            json!([{"op": "set", "id": "house", "at": "below roof"}]),
        ] {
            assert!(refused(edits).contains("depends on itself; give it a point"));
        }
        assert!(refused(json!([{"kind": "box", "at": "above a"}])).contains("by `a`, which is an arrow"));
        // The roof would be cut off, or reach too far when the house takes it along.
        for id in ["roof", "house"] {
            assert!(
                refused(json!([{"op": "set", "id": id, "at": [99900, 0]}])).contains("`roof` would be too far away")
            );
        }
        assert!(refused(json!([{"op": "set", "id": "name", "at": [100001, 0]}])).contains("too far"));
    }

    #[test]
    fn words_keep_to_the_width_of_their_box() {
        let words = "one two three four five";
        let stage = sketch(json!([
            {"kind": "box", "id": "narrow", "text": words, "size": [100, 150]},
            {"kind": "box", "id": "free", "text": words},
        ]));
        let wide = |id: &str| written(stage.current().unwrap().thing(id).unwrap()).1[0];
        assert!(wide("narrow") <= 80.0 && wide("free") > 100.0);
    }

    #[test]
    fn words_get_smaller_before_they_stick_out_or_break() {
        for (kind, text, size) in
            [("box", "house", [30, 60]), ("box", "to the station", [90, 40]), ("oval", "station", [60, 40])]
        {
            let stage = sketch(json!([{"kind": kind, "id": "x", "text": text, "size": size}]));
            let (lines, [wide, high], style) = written(stage.current().unwrap().thing("x").unwrap());
            assert!(wide <= size[0] as f32 && high <= size[1] as f32, "{lines:?} {wide} {high}");
            assert!(style.size < SIZES[0] && lines.join(" ") == text, "{lines:?} {}", style.size);
        }
        // At some point not even that helps.
        for (text, size) in
            [("Pay electricity bill", [30, 30]), ("incomprehensible", [20, 11]), ("a b c d e f", [12, 12])]
        {
            let stage = sketch(json!([{"kind": "box", "id": "x", "text": text, "size": size}]));
            let (lines, [wide, high], _) = written(stage.current().unwrap().thing("x").unwrap());
            assert!(wide <= size[0] as f32 && high <= size[1] as f32, "{lines:?} {wide} {high}");
            assert!(lines.last().unwrap().ends_with('…'), "{lines:?}");
        }
        // And then there is no room for anything.
        for (text, size) in [("WWWWW", [5, 15]), ("I", [20, 3]), ("🌍", [7, 25]), ("a b", [1, 1])] {
            let stage = sketch(json!([{"kind": "box", "id": "x", "text": text, "size": size}]));
            let (_, [wide, high], _) = written(stage.current().unwrap().thing("x").unwrap());
            assert!(wide <= size[0] as f32 && high <= size[1] as f32, "{text}: {wide} {high}");
        }
    }

    #[test]
    fn a_path_with_several_strokes_has_its_arrow_at_the_end() {
        let stage = sketch(json!([{"kind": "path", "id": "p", "d": "M0 0 H100 M200 0 H300", "arrow": "both"}]));
        let shapes = node(&stage, "p").shapes.into_iter();
        let heads: Vec<_> =
            shapes.filter_map(|s| if let Shape::Curve { heads, .. } = s { Some(heads) } else { None }).collect();
        assert_eq!(heads, [[true, false], [false; 2], [false, true], [false; 2]]);
    }

    #[test]
    fn mistakes_are_named() {
        let error = |edit: Value| house().apply(&[edit]).unwrap_err();
        assert!(error(json!({"kind": "path", "d": "circle"})).contains("SVG path data"));
        assert!(error(json!({"op": "set", "id": "house", "on": "knob"})).contains("cannot be `on` itself"));
        assert!(error(json!({"op": "tidy"})).contains("nothing to arrange"));
    }

    #[test]
    fn something_without_a_place_is_put_beside_the_rest() {
        let stage = house().apply(&[json!({"kind": "box", "id": "shed", "text": "shed"})]).unwrap().stage;
        assert!(pos(&stage, "shed")[0] > 570.0);
    }

    #[test]
    fn a_box_takes_a_new_size_and_keeps_its_place_and_its_parts() {
        let before = house();
        let surface = before.current().unwrap();
        let edits = Sketch.gesture(surface, "house", Gesture::Resize([410.4, 3.0]));
        assert_eq!(edits, [json!({"op": "set", "id": "house", "size": [410.0, 28.0]})]);
        let after = before.apply(&edits).unwrap().stage;
        let thing = |stage: &Stage, id: &str| stage.current().unwrap().thing(id).unwrap().clone();
        assert_eq!(thing(&after, "house").pos, thing(&before, "house").pos);
        assert_eq!(thing(&after, "roof"), thing(&before, "roof"));
        let area = node(&after, "house").area;
        assert_eq!([area.w, area.h], [410.0, 28.0]);
        // A thin side stays thin while the other is pulled, and back at its size a shape is what it was.
        let wall = json!({"kind": "box", "id": "wall", "at": [0, 900], "size": [600, 10]});
        let plain = json!({"kind": "box", "id": "plain", "text": "shed", "at": [0, 1200]});
        let stage = before.apply(&[wall, plain]).unwrap().stage;
        let surface = stage.current().unwrap();
        let edits = Sketch.gesture(surface, "wall", Gesture::Resize([700.0, 10.0]));
        assert_eq!(edits, [json!({"op": "set", "id": "wall", "size": [700.0, 10.0]})]);
        let edits = Sketch.gesture(surface, "wall", Gesture::Resize([600.0, 4.0]));
        assert!(stage.apply(&edits).unwrap().stage.looks_like(&stage));
        assert_eq!(stage.apply(&edits).unwrap().stage.current().unwrap().thing("wall"), surface.thing("wall"));
        let edits = Sketch.gesture(surface, "plain", Gesture::Resize(extent(surface.thing("plain").unwrap()).0));
        assert_eq!(stage.apply(&edits).unwrap().stage.current().unwrap().thing("plain"), surface.thing("plain"));
        let surface = before.current().unwrap();
        // Words, drawn lines and arrows are as big as what they say.
        for id in ["roof", "name", "a"] {
            assert!(Sketch.gesture(surface, id, Gesture::Resize([200.0, 200.0])).is_empty(), "{id}");
            assert_eq!(Sketch.handle(surface, surface.thing(id).unwrap()), None);
        }
        assert_eq!(Sketch.handle(surface, surface.thing("knob").unwrap()), Some("size"));
    }

    #[test]
    fn a_picture_takes_a_new_size_in_its_own_shape_and_its_title_does_not_count() {
        let hash = crate::assets::store().put(&crate::assets::samples::png(400, 200)).unwrap().hash;
        let before = stage(json!([
            {"op": "open", "surface": "s", "module": "sketch"},
            {"kind": "image", "id": "map", "image": hash, "title": "Route", "at": [100, 50]},
        ]));
        let surface = before.current().unwrap();
        let map = surface.thing("map").unwrap();
        assert_eq!(Sketch.handle(surface, map), Some("size"));
        // It is shown 360 by 180, and with its title it takes more room than that.
        assert_eq!(map.props["size"], json!([360, 180]));
        assert!(extent(map).0[1] > 180.0);
        // The side that is pulled further counts, and the other one follows in the picture's shape.
        let size = |asked: [f32; 2]| Sketch.gesture(surface, "map", Gesture::Resize(asked))[0]["size"].clone();
        assert_eq!(size([540.0, 190.0]), json!([540.0, 270.0]));
        assert_eq!(size([300.0, 240.0]), json!([480.0, 240.0]));
        assert_eq!(size([180.0, 90.0]), json!([180.0, 90.0]));
        // It gets neither too small to take hold of nor larger than anything else, and keeps its shape there too.
        assert_eq!(size([2.0, 1.0]), json!([56.0, 28.0]));
        assert_eq!(size([90000.0, 10.0]), json!([4000.0, 2000.0]));
        // A picture too long and thin for both ends of that room keeps to the larger end, and gets thinner.
        let strip = stage(json!([
            {"op": "open", "surface": "s", "module": "sketch"},
            {"kind": "image", "id": "strip", "image": hash, "size": [10000, 40]},
        ]));
        let pulled = Sketch.gesture(strip.current().unwrap(), "strip", Gesture::Resize([2000.0, 8.0]));
        assert_eq!(pulled[0]["size"], json!([4000.0, 16.0]));
        // The thinnest picture there can be stays 1 thin, lying or standing, so that its new size is still one.
        let hairs = [([10000, 1], [2000.0, 1.0], [4000.0, 1.0]), ([1, 10000], [1.0, 2000.0], [1.0, 4000.0])];
        for (given, asked, size) in hairs {
            let hair = stage(json!([
                {"op": "open", "surface": "s", "module": "sketch"},
                {"kind": "image", "id": "hair", "image": hash, "size": given},
            ]));
            let edits = Sketch.gesture(hair.current().unwrap(), "hair", Gesture::Resize(asked));
            let after = hair.apply(&edits).unwrap().stage;
            assert_eq!(after.current().unwrap().thing("hair").unwrap().props["size"], json!(size));
        }
        // Pulled out and back, it is what it was.
        let edits = Sketch.gesture(surface, "map", Gesture::Resize([360.0, 180.0]));
        assert_eq!(before.apply(&edits).unwrap().stage.current().unwrap().thing("map"), Some(map));
        // The new size is the picture's, so that the title still stands under it, and its place stays.
        let after = before.apply(&Sketch.gesture(surface, "map", Gesture::Resize([540.0, 270.0]))).unwrap().stage;
        let frame = node(&after, "map").shapes.into_iter().find_map(|shape| match shape {
            Shape::Image { rect, .. } => Some([rect.w, rect.h]),
            _ => None,
        });
        assert_eq!(frame, Some([540.0, 270.0]));
        assert_eq!(pos(&after, "map"), pos(&before, "map"));
    }
}
