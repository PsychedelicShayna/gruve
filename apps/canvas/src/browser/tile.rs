//! The tile: a page as a thing on a board. It is a frame with the page's name and nothing of what the page shows, so
//! everything that renders the scene (a picture for the assistant, an export, a preview) gets the blank frame by
//! structure. The window draws the page over it, from what the door sends.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use serde_json::{Map, Value};

use crate::scene::{Rect, Shape};
use crate::schema::{Field, Kind, Type};
use crate::stage::{Stage, Surface, Thing};
use crate::text::{self, Style};

/// The module whose surfaces hold pages.
const HOST: &str = "board";
/// The room above the picture, where the caption is, and beside and below it. The window's script knows the same two.
pub const TOP: f32 = 44.0;
pub const PAD: f32 = 20.0;
/// As wide as an embed, and as high as the page's own shape needs under the caption.
const DEFAULT: [f32; 2] = [640.0, 439.0];
/// Never smaller, so that the tile stays an easy target.
const LEAST: [f32; 2] = [320.0, 240.0];
const CAPTION: Style = Style::body(15.0, 650);

pub const KIND: Kind = Kind {
    name: "page",
    about: "a web page that this canvas was started with, as a tile; the person opens and uses it, you can only place it",
    fields: &[
        Field::new("name", Type::Text).required().about("which page, by the name it was started with"),
        Field::new("size", Type::Size).about("[width, height], 640 by 439 if left out, never under 320 by 240"),
        Field::new("at", Type::Place)
            .about("only when a person asks for a place: \"right of a\", \"below a\", \"between a and b\", [x,y]"),
    ],
};

static ON: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
thread_local! {
    /// Tests run side by side in one process, so each turns the switch on for itself.
    static ON_HERE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether this canvas was started with pages. Without them the guide does not name the kind and nothing can make one,
/// but a saved one is still read, painted, moved and removed.
pub fn on() -> bool {
    #[cfg(test)]
    if ON_HERE.get() {
        return true;
    }
    ON.load(Relaxed)
}

/// Only `Browser::start` calls this, once.
pub(super) fn switch_on() {
    #[cfg(test)]
    ON_HERE.set(true);
    #[cfg(not(test))]
    ON.store(true, Relaxed);
}

/// For a test that needs a canvas without pages after it made a tile, as a file from a canvas with pages holds one.
#[cfg(test)]
pub fn switch_off_here() {
    ON_HERE.set(false);
}

/// Whether the guide speaks of a kind: of this one only with the switch.
pub fn told(kind: &Kind) -> bool {
    kind.name != KIND.name || on()
}

/// Whether a thing of a kind may be put. A tile that is `there` already may be replaced, so that a saved tile can still
/// be moved and resized by a canvas without pages. Something else that is there does not become a tile.
pub fn admit(kind: &Kind, there: bool) -> Result<(), String> {
    if told(kind) || there {
        return Ok(());
    }
    Err("this canvas was started without pages, so it cannot make a `page`; \
         the person starts it with --browser and --page for that"
        .into())
}

/// The room a tile takes on its board.
pub fn size(thing: &Thing) -> [f32; 2] {
    let given = thing.props.get("size").and_then(Value::as_array).filter(|sides| sides.len() == 2);
    let side = |i: usize| given.and_then(|sides| sides[i].as_f64()).map_or(DEFAULT[i], |s| (s as f32).max(LEAST[i]));
    [side(0), side(1)]
}

/// The frame and the name, around the middle of the tile. Without the switch it says that no page is behind it.
pub fn shapes(thing: &Thing, r: Rect) -> Vec<Shape> {
    let caption = vec![text::clip(thing.text("name"), CAPTION, r.w / 2.0)];
    let mut shapes = vec![
        Shape::Rect { rect: r, r: 16.0, fill: Some("panel".into()), stroke: None, width: 0.0, lift: true },
        Shape::Rect {
            rect: r,
            r: 16.0,
            fill: Some("ink/3".into()),
            stroke: Some("ink/16".into()),
            width: 1.5,
            lift: false,
        },
        Shape::text([r.x + PAD, r.y + 14.0], caption, CAPTION, 1.4, "ink/70"),
    ];
    if !on() {
        let middle = [0.0, (TOP - PAD) / 2.0 - CAPTION.size / 2.0];
        let says = vec!["not connected".to_owned()];
        shapes.push(Shape::text(middle, says, Style::body(15.0, 420), 1.4, "ink/50").centered());
    }
    shapes
}

/// The tiles on a surface: which thing shows which page, for the window. Each is also called by its page's name, so
/// that it lights up when the assistant speaks of it.
pub fn among(surface: &Surface, names: &mut Map<String, Value>) -> Map<String, Value> {
    let tiles = surface.things.iter().filter(|t| surface.module == HOST && t.kind == KIND.name);
    let mut pages = Map::new();
    for tile in tiles {
        names.insert(tile.id.clone(), tile.text("name").into());
        pages.insert(tile.id.clone(), tile.text("name").into());
    }
    pages
}

/// Whether a board of this canvas has a tile of the page with this name.
pub fn holds(stage: &Stage, name: &str) -> bool {
    let tiles = stage.surfaces.iter().filter(|s| s.module == HOST).flat_map(|s| &s.things);
    tiles.filter(|t| t.kind == KIND.name).any(|t| t.text("name") == name)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::modules;
    use crate::stage::tests::stage;

    const BOARD: &str = r#"[{"op":"open","surface":"s","module":"board"},{"kind":"page","id":"p","name":"docs"}]"#;

    fn texts(stage: &Stage) -> Vec<String> {
        let scene = crate::embed::scene(stage, stage.surface("s").unwrap());
        let node = scene.nodes.iter().find(|n| n.thing.as_deref() == Some("p")).expect("the tile is painted");
        let lines = node.shapes.iter().filter_map(|shape| match shape {
            Shape::Text { lines, .. } => Some(lines.join(" ")),
            _ => None,
        });
        lines.collect()
    }

    #[test]
    fn without_the_switch_no_page_can_be_made_and_the_guide_is_silent_about_them() {
        let edits: Vec<Value> = serde_json::from_str(BOARD).unwrap();
        let refused = Stage::default().apply(&edits).map(|_| ()).unwrap_err();
        assert!(refused.contains("started without pages"), "{refused}");
        assert!(!modules::guide().contains("- page:"));
        // Nor does something that is there already become one, and a kind that does not exist is not answered with it.
        let card =
            json!([{"op": "open", "surface": "s", "module": "board"}, {"kind": "card", "id": "a", "title": "Form"}]);
        let stage = stage(card);
        let refused = stage.apply(&[json!({"kind": "page", "id": "a", "name": "docs"})]).map(|_| ()).unwrap_err();
        assert!(refused.contains("started without pages"), "{refused}");
        let unknown = stage.apply(&[json!({"kind": "nothing", "id": "b"})]).map(|_| ()).unwrap_err();
        assert!(unknown.contains("has no kind") && !unknown.contains("page"), "{unknown}");
    }

    #[test]
    fn with_the_switch_a_board_holds_a_tile_that_says_its_name_and_nothing_else() {
        switch_on();
        assert!(modules::guide().contains("- page: a web page that this canvas was started with"));
        let stage = stage(serde_json::from_str(BOARD).unwrap());
        assert_eq!(texts(&stage), ["docs"]);
        let surface = stage.surface("s").unwrap();
        let (tile, mut names) = (surface.thing("p").unwrap(), Map::new());
        assert_eq!((tile.n, size(tile)), (1, DEFAULT));
        assert_eq!(among(surface, &mut names), json!({"p": "docs"}).as_object().unwrap().clone());
        assert_eq!(names["p"], "docs");
        // The assistant can move it and give it a size like any other box, and cannot give it an address.
        let moved = stage.apply(&[json!({"op": "set", "id": "p", "at": [400, 0], "size": [100, 100]})]).unwrap().stage;
        assert_eq!(size(moved.surface("s").unwrap().thing("p").unwrap()), LEAST);
        assert!(stage.apply(&[json!({"op": "set", "id": "p", "url": "https://elsewhere.example"})]).is_err());
    }

    #[test]
    fn a_saved_tile_is_painted_as_not_connected_when_the_canvas_has_no_pages() {
        switch_on();
        let saved = serde_json::to_string(&stage(serde_json::from_str(BOARD).unwrap())).unwrap();
        ON_HERE.set(false);
        let stage = Stage::load(&saved).unwrap();
        assert_eq!(texts(&stage), ["docs", "not connected"]);
        // It can still be moved and removed, and no second one can be made.
        let moved = stage.apply(&[json!({"op": "set", "id": "p", "at": [400, 0]})]).unwrap().stage;
        assert!(moved.apply(&[json!({"kind": "page", "id": "q", "name": "docs"})]).is_err());
        assert!(
            moved.apply(&[json!({"op": "remove", "id": "p"})]).unwrap().stage.surface("s").unwrap().things.is_empty()
        );
    }
}
