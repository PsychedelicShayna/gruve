//! The `image` kind, for every module that can show a picture between its other things.
//!
//! A module adds [`kind`]'s fields to its vocabulary, calls [`settle`] when it settles, takes the room from [`layout`]
//! and the shapes from [`shapes`]. The picture itself is kept elsewhere, see [`crate::assets`]; a thing only names it.

use serde_json::{Map, Value, json};

use crate::assets;
use crate::scene::{Fit, Rect, Shape};
use crate::schema::{Field, Type};
use crate::stage::{Surface, Thing};
use crate::text::{self, Style};

pub const NAME: &str = "image";
pub const ABOUT: &str = "a picture that is on the canvas already, shown once more or anew";

pub const IMAGE: Field = Field::new("image", Type::Picture)
    .required()
    .about("the hash of the picture, copied from a thing that shows it; pictures get on the canvas by a person");
pub const TITLE: Field = Field::new("title", Type::Text).about("what it shows, in a few words; written under it");
pub const SIZE: Field =
    Field::new("size", Type::Size).about("[width, height]; leave out to keep its own shape, null to get that back");
pub const FIT: Field = Field::new("fit", Type::Choice(&["contain", "cover"])).about(
    "in a size of another shape: all of it with room around it, or filling the size and cut off; contain if left out",
);

/// The room a picture takes if nobody says otherwise: about as much as a large card.
const ROOM: [f32; 2] = [360.0, 270.0];
/// Smaller than this, a picture is hard to hit and to see.
const LEAST: f32 = 24.0;
/// For a picture whose file is gone.
const UNKNOWN: [f32; 2] = [320.0, 240.0];
const UNDER: f32 = 8.0;

pub fn is(thing: &Thing) -> bool {
    thing.kind == NAME
}

/// How large a picture of this many pixels is shown: in its own shape, never larger than itself or the usual room.
pub fn fitting([wide, high]: [u32; 2]) -> [u32; 2] {
    let (wide, high) = (wide as f32, high as f32);
    let scale = (ROOM[0] / wide).min(ROOM[1] / high).min(1.0);
    [wide, high].map(|side| (side * scale).round().max(LEAST) as u32)
}

/// Gives every picture without a size the one that fits its shape. Then it is part of the thing, and the assistant
/// reads how large it is.
pub fn settle(surface: &mut Surface) {
    for thing in surface.things.iter_mut().filter(|t| is(t) && !t.props.contains_key(SIZE.name)) {
        if let Some(picture) = assets::store().picture(thing.text(IMAGE.name)) {
            thing.props.insert(SIZE.name.into(), json!(fitting(picture.size)));
        }
    }
}

/// Called when a thing was edited. A thing that is given another picture and no size takes that picture's shape, unless
/// its size was asked for: the one it had fitted the picture it showed.
pub fn edited(surface: &mut Surface, id: &str, given: &Map<String, Value>, before: Option<&Thing>) {
    let Some(before) = before.filter(|before| is(before)) else { return };
    let Some(thing) = surface.things.iter_mut().find(|t| t.id == id && is(t)) else { return };
    if given.contains_key(SIZE.name) || thing.text(IMAGE.name) == before.text(IMAGE.name) {
        return;
    }
    let fitted = assets::store().picture(before.text(IMAGE.name)).map(|picture| json!(fitting(picture.size)));
    if fitted.is_some() && thing.props.get(SIZE.name) == fitted.as_ref() {
        thing.props.remove(SIZE.name);
    }
}

/// Where the parts of a picture are, around the centre of the whole.
pub struct Layout {
    /// The room for all of it.
    pub size: [f32; 2],
    pub frame: Rect,
    /// The lines of the title, and the point they hang from.
    pub title: Vec<String>,
    pub title_at: [f32; 2],
}

pub fn layout(thing: &Thing, style: Style, leading: f32) -> Layout {
    let [wide, high] = frame(thing);
    let words = thing.text(TITLE.name).trim();
    let title = if words.is_empty() { vec![] } else { text::wrap(words, style, wide.max(160.0)) };
    let below = if title.is_empty() { 0.0 } else { UNDER + title.len() as f32 * style.size * leading };
    let widest = title.iter().map(|line| text::width(line, style)).fold(wide, f32::max).ceil();
    let size = [widest, (high + below).ceil()];
    let top = -size[1] / 2.0;
    Layout { size, frame: Rect::new(-wide / 2.0, top, wide, high), title, title_at: [0.0, top + high + UNDER] }
}

/// How large the picture itself is shown, without the title under it.
pub fn frame(thing: &Thing) -> [f32; 2] {
    let given = thing.props.get(SIZE.name).and_then(|size| Some([size[0].as_f64()? as f32, size[1].as_f64()? as f32]));
    given.unwrap_or(UNKNOWN)
}

/// The size a picture gets when a pointer pulls its corner until it would be `asked` big. It keeps the shape it has:
/// the side that was pulled further counts, and the other follows. No side leaves the room between `least` and `most`,
/// except one that is already thinner than `least`, which may stay so. `most` counts before `least`: a picture so long
/// and thin that it cannot keep both gets thinner, though never thinner than 1, the least a size may say.
pub fn pulled(thing: &Thing, asked: [f32; 2], least: f32, most: f32) -> [f32; 2] {
    let now = frame(thing);
    let (thin, long) = (now[0].min(now[1]).max(1.0), now[0].max(now[1]).max(1.0));
    let by = (asked[0] / now[0].max(1.0)).max(asked[1] / now[1].max(1.0));
    let by = by.max((least / thin).min(1.0)).min(most / long);
    now.map(|side| (side * by).round().max(1.0))
}

/// A picture and its title. `ground` is what shows through a picture that is transparent in places, if anything.
pub fn shapes(thing: &Thing, style: Style, leading: f32, ground: Option<&str>, ink: &str) -> Vec<Shape> {
    let Layout { frame, title, title_at, .. } = layout(thing, style, leading);
    let r = 10.0;
    let mut shapes = Vec::new();
    if let Some(ground) = ground {
        shapes.push(Shape::Rect { rect: frame, r, fill: Some(ground.into()), stroke: None, width: 0.0, lift: true });
    }
    let fit = if thing.text(FIT.name) == "cover" { Fit::Cover } else { Fit::Contain };
    shapes.push(Shape::Image { asset: thing.text(IMAGE.name).to_owned(), rect: frame, r, fit });
    if !title.is_empty() {
        shapes.push(Shape::text(title_at, title, style, leading, ink).centered());
    }
    shapes
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::assets::samples;
    use crate::stage::{Stage, tests::stage};

    /// A picture of this size that the canvas has, as a thing would name it.
    fn kept(wide: u32, high: u32) -> String {
        assets::store().put(&samples::png(wide, high)).unwrap().hash
    }

    fn image(stage: &Stage, id: &str) -> (Value, Rect) {
        let surface = stage.current().unwrap();
        let node = surface.module().paint(surface).nodes.into_iter().find(|n| n.thing.as_deref() == Some(id)).unwrap();
        let shown = node.shapes.iter().find_map(|shape| match shape {
            Shape::Image { asset, rect, .. } => Some((json!(asset), *rect)),
            _ => None,
        });
        shown.expect("an image is painted")
    }

    #[test]
    fn a_picture_is_shown_in_its_own_shape_and_no_larger_than_it_is() {
        assert_eq!(fitting([3600, 1800]), [360, 180]);
        assert_eq!(fitting([900, 2700]), [90, 270]);
        assert_eq!(fitting([120, 80]), [120, 80]);
        assert_eq!(fitting([4000, 2]), [360, 24]);
    }

    #[test]
    fn boards_and_sketches_show_a_picture_as_a_thing_with_a_number() {
        let hash = kept(1440, 720);
        for module in ["board", "sketch"] {
            let stage = stage(json!([
                {"op": "open", "surface": "s", "module": module, "title": "Trip"},
                {"kind": "image", "id": "map", "image": hash, "title": "Route", "at": [100, 50]},
            ]));
            let thing = stage.current().unwrap().thing("map").unwrap();
            assert_eq!((thing.n, thing.name(), thing.pos), (1, "Route", Some([100.0, 50.0])), "{module}");
            assert_eq!(thing.props["size"], json!([360, 180]), "{module}");
            let (asset, frame) = image(&stage, "map");
            assert_eq!((asset, [frame.w, frame.h]), (json!(hash), [360.0, 180.0]), "{module}");
            // What the assistant reads names the picture, so that it can show it again, and holds none of its bytes.
            let read = stage.describe();
            assert!(read.contains(&format!("#1 map image image:\"{hash}\" title:\"Route\"")), "{read}");
            assert!(serde_json::to_string(&stage).unwrap().len() < 600);
        }
    }

    #[test]
    fn a_size_that_is_asked_for_stays_and_null_brings_back_the_own_shape() {
        let hash = kept(800, 800);
        let stage = stage(json!([
            {"op": "open", "surface": "s", "module": "board", "title": "Trip"},
            {"kind": "image", "id": "a", "image": hash, "size": [400, 100], "fit": "cover"},
        ]));
        assert_eq!(image(&stage, "a").1.w, 400.0);
        let stage = stage.apply(&[json!({"op": "set", "id": "a", "size": null})]).unwrap().stage;
        let frame = image(&stage, "a").1;
        assert_eq!([frame.w, frame.h], [270.0, 270.0]);
    }

    #[test]
    fn another_picture_in_the_same_thing_takes_its_own_shape_unless_a_size_was_asked_for() {
        let (lying, upright) = (kept(1440, 720), kept(500, 1000));
        for module in ["board", "sketch"] {
            let stage = stage(json!([
                {"op": "open", "surface": "s", "module": module, "title": "Trip"},
                {"kind": "image", "id": "own", "image": lying, "at": [0, 0]},
                {"kind": "image", "id": "asked", "image": lying, "size": [200, 200], "at": [500, 0]},
            ]));
            let swap = |id: &str| json!({"op": "set", "id": id, "image": upright});
            let stage = stage.apply(&[swap("own"), swap("asked")]).unwrap().stage;
            let sizes = ["own", "asked"].map(|id| image(&stage, id).1).map(|frame| [frame.w, frame.h]);
            assert_eq!(sizes, [[135.0, 270.0], [200.0, 200.0]], "{module}");
        }
    }

    #[test]
    fn only_a_picture_that_the_canvas_has_can_be_shown() {
        let open = json!({"op": "open", "surface": "s", "module": "board", "title": "Trip"});
        let nowhere = assets::sha256(b"a picture nobody gave the canvas");
        for wrong in [json!(nowhere), json!("https://example.com/cat.png"), json!("../canvas.json"), json!(7)] {
            let error = Stage::default().apply(&[open.clone(), json!({"kind": "image", "image": wrong})]).unwrap_err();
            assert!(error.contains("`image` of image `image-1` must be the hash of a picture"), "{error}");
        }
    }

    #[test]
    fn a_drawing_whose_picture_is_gone_still_opens() {
        let gone = assets::sha256(b"a picture whose file was deleted");
        let saved = json!({"shown": ["s"], "surfaces": [{"id": "s", "module": "board", "title": "Trip", "options": {},
            "next_n": 2, "things": [{"id": "a", "n": 1, "kind": "image", "pos": [0, 0], "props": {"image": gone}}]}]});
        let stage = Stage::load(&saved.to_string()).unwrap();
        let frame = image(&stage, "a").1;
        assert_eq!([frame.w, frame.h], UNKNOWN);
    }

    #[test]
    fn a_picture_on_a_board_is_placed_and_grouped_like_a_card() {
        let hash = kept(300, 200);
        let stage = stage(json!([
            {"op": "open", "surface": "s", "module": "board", "title": "Trip"},
            {"kind": "card", "id": "plan", "title": "Plan"},
            {"kind": "image", "id": "map", "image": hash},
            {"kind": "link", "id": "l", "from": "plan", "to": "map"},
            {"kind": "group", "id": "g", "title": "Day one", "of": ["plan", "map"]},
        ]));
        let surface = stage.current().unwrap();
        let (plan, map) = (surface.thing("plan").unwrap().pos.unwrap(), surface.thing("map").unwrap().pos.unwrap());
        assert!(map[0] > plan[0] + 150.0, "{plan:?} {map:?}");
        let nodes = surface.module().paint(surface).nodes;
        assert!(nodes.iter().find(|n| n.key == "map").unwrap().drag);
    }

    #[test]
    fn a_picture_in_a_sketch_can_carry_what_is_drawn_on_it() {
        let hash = kept(600, 400);
        let stage = stage(json!([
            {"op": "open", "surface": "s", "module": "sketch", "title": "Plan"},
            {"kind": "image", "id": "photo", "image": hash, "at": [300, 200]},
            {"kind": "oval", "id": "mark", "on": "photo", "at": [320, 210], "size": [40, 40]},
        ]));
        let moved = stage.apply(&[json!({"op": "set", "id": "photo", "at": [400, 200]})]).unwrap().stage;
        assert_eq!(moved.current().unwrap().thing("mark").unwrap().pos, Some([420.0, 210.0]));
        let surface = moved.current().unwrap();
        let node = surface.module().paint(surface).nodes.into_iter().find(|n| n.key == "photo").unwrap();
        // All of it reacts to a pointer, not only where something is drawn.
        assert!(node.drag && !node.traced);
    }
}
