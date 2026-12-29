//! Embeds: a board shows another surface among its cards.
//!
//! A surface keeps one module. Kinds mix by reference: an `embed` on a board names a source surface, and whenever the
//! board is painted the source is painted by its own module, scaled into the embed's frame and added to the board's
//! display list as plain nodes. Nothing of the source is copied into the board, so what it shows cannot go stale.

use serde_json::Value;

use crate::scene::{Node, Rect, Scene, Shape};
use crate::schema::{Field, Kind, Type};
use crate::stage::{Stage, Surface, Thing};
use crate::text::{self, Style};

/// The module whose surfaces hold embeds. It cannot be a source, so nothing is ever nested and nothing goes in a circle.
const HOST: &str = "board";

const DEFAULT: [f32; 2] = [640.0, 360.0];
/// Never smaller, so that the frame stays an easy target.
const LEAST: [f32; 2] = [200.0, 140.0];
/// The longest side a pointer can give it.
const MOST: f32 = 4000.0;
const CAPTION: Style = Style::body(15.0, 650);
/// Room between the frame and what it shows: at the sides and the bottom, and at the top, where the caption is.
const PAD: f32 = 20.0;
const TOP: f32 = 44.0;

pub const KIND: Kind = Kind {
    name: "embed",
    about: "another surface, such as a chart, shown here and kept up to date; it is one thing with one number",
    fields: &[
        Field::new("source", Type::Text).required().about("the id of the surface to show; not a board"),
        Field::new("size", Type::Size).about("[width, height], 640 by 360 if left out, never under 200 by 140"),
        Field::new("at", Type::Place)
            .about("only when a person asks for a place: \"right of a\", \"below a\", \"between a and b\", [x,y]"),
    ],
};

/// The room an embed takes on its board.
pub fn size(thing: &Thing) -> [f32; 2] {
    let given = thing.props.get("size").and_then(Value::as_array).filter(|sides| sides.len() == 2);
    let side = |i: usize| given.and_then(|sides| sides[i].as_f64()).map_or(DEFAULT[i], |s| (s as f32).max(LEAST[i]));
    [side(0), side(1)]
}

/// The size a pointer asks for, kept between the least an embed can be and what a board has room for.
pub fn size_within(size: [f32; 2]) -> [f32; 2] {
    [0, 1].map(|i| size[i].clamp(LEAST[i], MOST))
}

/// The embeds on a surface, each with the id of the surface it shows.
pub fn sources(surface: &Surface) -> impl Iterator<Item = (&Thing, &str)> {
    let embeds = surface.things.iter().filter(|t| surface.module == HOST && t.kind == KIND.name);
    embeds.map(|t| (t, t.text("source")))
}

/// What an embed of this surface is called: its title, or its id while it has none.
pub fn title(source: &Surface) -> &str {
    if source.title.is_empty() { &source.id } else { &source.title }
}

/// What no surface can check by itself: every embed shows a surface that exists and that holds no embeds of its own.
pub fn check(stage: &Stage) -> Result<(), String> {
    for host in &stage.surfaces {
        for (thing, source) in sources(host) {
            let name = format!("embed `{}` (#{}) on `{}`", thing.id, thing.n, host.id);
            match stage.surface(source) {
                None => {
                    return Err(format!(
                        "{name} shows surface `{source}`, which is not there; remove the embed too or keep the surface"
                    ));
                }
                Some(found) if found.module == HOST => {
                    return Err(format!(
                        "{name} cannot show `{source}`, which is a {HOST} itself; put its things on `{}` instead",
                        host.id
                    ));
                }
                // chats: a page of a feed is painted for its own surface only, and an embed would show none of it.
                Some(found) if found.module == crate::modules::chat::NAME => {
                    return Err(format!("{name} cannot show `{source}`: a chat is shown as a surface of its own"));
                }
                Some(_) => {}
            }
        }
    }
    Ok(())
}

/// A surface as it is painted, with what its embeds show. This is the way to paint a surface for anyone who looks at it.
pub fn scene(stage: &Stage, surface: &Surface) -> Scene {
    let mut scene = surface.module().paint(surface);
    for (thing, source) in sources(surface) {
        let Some(source) = stage.surface(source).filter(|s| s.module != HOST) else { continue };
        let Some(at) = scene.nodes.iter().position(|n| n.thing.as_deref() == Some(&thing.id)) else { continue };
        let frame = &mut scene.nodes[at];
        let [w, h] = size(thing);
        let outer = Rect::centered(frame.at, [w, h]);
        let caption = vec![text::clip(title(source), CAPTION, w - 28.0 - PAD)];
        frame.shapes.push(Shape::text([28.0 - w / 2.0, 14.0 - h / 2.0], caption, CAPTION, 1.4, "ink/70"));
        let inner = Rect::new(outer.x + PAD, outer.y + TOP, w - 2.0 * PAD, h - TOP - PAD);
        match composed(&thing.id, source, inner).or_else(|| picture(source, inner)) {
            Some(nodes) => drop(scene.nodes.splice(at + 1..at + 1, nodes)),
            None => {
                let line = vec![format!("{} · open to see", source.module)];
                let middle = [0.0, (TOP - PAD) / 2.0 - CAPTION.size / 2.0];
                let says = Shape::text(middle, line, Style::body(15.0, 420), 1.4, "ink/50").centered();
                scene.nodes[at].shapes.push(says);
            }
        }
    }
    scene
}

/// The source's own scene as nodes of the host: scaled to fit `inner`, centred in it, and keyed below the embed. They
/// name no thing, so a pointer goes through them to the frame and the embed stays one thing with one number. `None` if
/// the scene cannot be drawn flat.
fn composed(id: &str, source: &Surface, inner: Rect) -> Option<Vec<Node>> {
    let Scene { bounds, nodes, space, .. } = source.module().paint(source);
    if space.is_some() {
        return None;
    }
    if nodes.is_empty() {
        return Some(Vec::new());
    }
    // No least scale: nothing clips what is shown, so however large the source is, it has to fit. A single straight
    // line has no height or no width, and is fitted by its other side.
    let fit = |room: f32, needed: f32| if needed > 0.0 { room / needed } else { f32::INFINITY };
    let k = fit(inner.w, bounds.w).min(fit(inner.h, bounds.h)).min(3.0);
    let origin = [inner.x + (inner.w - bounds.w * k) / 2.0, inner.y + (inner.h - bounds.h * k) / 2.0];
    let onto = |node: Node| {
        Some(Node {
            key: format!("{id}/{}", node.key),
            thing: None,
            part: None,
            n: None,
            at: [origin[0] + (node.at[0] - bounds.x) * k, origin[1] + (node.at[1] - bounds.y) * k],
            area: times(node.area, k),
            traced: node.traced,
            drag: false,
            enter: node.enter,
            shapes: node.shapes.into_iter().map(|shape| scaled(shape, k)).collect::<Option<_>>()?,
        })
    };
    nodes.into_iter().map(onto).collect()
}

/// A picture of a source that cannot be composed, such as a scene in space. There is none yet: it needs a shape that
/// shows an image and something that renders a surface to one. Until then such an embed is a frame that says what to
/// open. Whoever adds the picture changes this function and nothing that is stored.
fn picture(_source: &Surface, _inner: Rect) -> Option<Vec<Node>> {
    None
}

fn times(rect: Rect, k: f32) -> Rect {
    Rect::new(rect.x * k, rect.y * k, rect.w * k, rect.h * k)
}

/// A shape `k` times as large around its node's origin, or `None` for one that is not flat or not known here. A new flat
/// shape needs an arm of its own.
fn scaled(shape: Shape, k: f32) -> Option<Shape> {
    let all = |points: Vec<[f32; 2]>| points.into_iter().map(|[x, y]| [x * k, y * k]).collect::<Vec<_>>();
    // A line stays visible however small its chart is.
    let line = |width: f32| if width > 0.0 { (width * k).max(0.75) } else { 0.0 };
    Some(match shape {
        Shape::Rect { rect, r, fill, stroke, width, lift } => {
            Shape::Rect { rect: times(rect, k), r: r * k, fill, stroke, width: line(width), lift }
        }
        Shape::Curve { points, stroke, width, dashed, heads } => {
            Shape::Curve { points: all(points), stroke, width: line(width), dashed, heads }
        }
        Shape::Area { points, base, fill } => Shape::Area { points: all(points), base: base * k, fill },
        Shape::Blob { outlines, fill } => Shape::Blob { outlines: outlines.into_iter().map(all).collect(), fill },
        Shape::Arc { inner, outer, from, sweep, fill } => {
            Shape::Arc { inner: inner * k, outer: outer * k, from, sweep, fill }
        }
        Shape::Text { at: [x, y], lines, size, leading, weight, font, fill, align, halo } => {
            Shape::Text { at: [x * k, y * k], lines, size: size * k, leading, weight, font, fill, align, halo }
        }
        Shape::Image { asset, rect, r, fit } => Shape::Image { asset, rect: times(rect, k), r: r * k, fit },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::modules;
    use crate::stage::tests::stage;

    /// A board with a card, and a donut chart that the board shows. The chart is made in the same batch.
    fn plan() -> Stage {
        stage(json!([
            {"op": "open", "surface": "plan", "module": "board", "title": "Plan"},
            {"kind": "card", "id": "a", "title": "Budget"},
            {"op": "open", "surface": "spend", "module": "chart", "title": "Spending"},
            {"kind": "series", "id": "costs", "as": "donut", "values": {"Rent": 900, "Food": 400}},
            {"op": "open", "surface": "plan"},
            {"kind": "embed", "id": "e", "source": "spend"},
        ]))
    }

    fn painted(stage: &Stage) -> Scene {
        scene(stage, stage.surface("plan").unwrap())
    }

    fn inside(scene: &Scene) -> Vec<&Node> {
        scene.nodes.iter().filter(|n| n.key.starts_with("e/")).collect()
    }

    fn frame(scene: &Scene) -> &Node {
        scene.nodes.iter().find(|n| n.key == "e").unwrap()
    }

    fn problem(stage: &Stage, edits: serde_json::Value) -> String {
        stage.apply(edits.as_array().unwrap()).unwrap_err()
    }

    #[test]
    fn one_batch_makes_a_chart_and_shows_it_on_the_board() {
        let stage = plan();
        assert_eq!(stage.shown, ["plan"]);
        let scene = painted(&stage);
        let embed = stage.surface("plan").unwrap().thing("e").unwrap();
        let frame = frame(&scene);
        assert_eq!((frame.thing.as_deref(), frame.n, frame.drag), (Some("e"), Some(embed.n), true));
        assert_eq!([frame.area.w, frame.area.h], DEFAULT);
        let source = stage.surface("spend").unwrap();
        let own = source.module().paint(source).nodes;
        let inside = inside(&scene);
        assert!(!own.is_empty());
        assert_eq!(inside.len(), own.len());
        for (node, own) in inside.iter().zip(&own) {
            assert_eq!(node.key, format!("e/{}", own.key));
            assert_eq!((&node.thing, &node.part, node.n, node.drag), (&None, &None, None, false));
        }
        // They come right after their frame, and so in front of it and behind what is painted later.
        let at = scene.nodes.iter().position(|n| n.key == "e").unwrap();
        assert!(scene.nodes[at + 1..=at + own.len()].iter().all(|n| n.key.starts_with("e/")));
        let caption = frame.shapes.iter().any(|s| matches!(s, Shape::Text { lines, .. } if lines == &["Spending"]));
        assert!(caption, "the frame says what it shows");
    }

    #[test]
    fn what_is_shown_fits_the_frame_and_moves_with_it() {
        let stage = plan();
        let scene = painted(&stage);
        let source = stage.surface("spend").unwrap();
        let own = source.module().paint(source);
        let frame = frame(&scene);
        let outer = Rect::centered(frame.at, DEFAULT);
        let inner = Rect::new(outer.x + PAD, outer.y + TOP, outer.w - 2.0 * PAD, outer.h - TOP - PAD);
        let k = (inner.w / own.bounds.w).min(inner.h / own.bounds.h);
        for (node, own) in inside(&scene).iter().zip(&own.nodes) {
            let area = Rect::new(node.at[0] + node.area.x, node.at[1] + node.area.y, node.area.w, node.area.h);
            let room = inner.grow(0.5);
            assert!(room.contains([area.x, area.y]) && room.contains([area.right(), area.bottom()]), "{area:?}");
            for (shape, own) in node.shapes.iter().zip(&own.shapes) {
                if let (Shape::Text { size, .. }, Shape::Text { size: natural, .. }) = (shape, own) {
                    assert!((size - natural * k).abs() < 0.01);
                }
            }
        }
        let moved = stage.apply(&[json!({"op": "set", "id": "e", "at": [2000, 900]})]).unwrap().stage;
        let after = painted(&moved);
        let by = |a: &Node, b: &Node| [b.at[0] - a.at[0], b.at[1] - a.at[1]];
        let step = by(frame, self::frame(&after));
        assert_ne!(step, [0.0, 0.0]);
        for (before, after) in inside(&scene).iter().zip(inside(&after)) {
            let own = by(before, after);
            assert!((own[0] - step[0]).abs() < 0.01 && (own[1] - step[1]).abs() < 0.01);
            assert_eq!(before.shapes, after.shapes);
        }
    }

    #[test]
    fn a_change_of_the_source_shows_on_the_board_at_once() {
        let stage = plan();
        let grown = json!({"op": "set", "surface": "spend", "id": "costs", "values": {"Food": 2400}});
        let changed = stage.apply(&[grown]).unwrap().stage;
        assert_eq!(stage.surface("plan"), changed.surface("plan"), "the board holds nothing of the chart");
        assert_ne!(painted(&stage), painted(&changed));
        assert_eq!(self::frame(&painted(&stage)), self::frame(&painted(&changed)));
    }

    #[test]
    fn an_embed_needs_a_source_that_is_there_and_is_no_board() {
        let stage = plan();
        let missing = problem(&stage, json!([{"kind": "embed", "id": "f", "source": "nowhere"}]));
        assert!(missing.contains("shows surface `nowhere`, which is not there"), "{missing}");
        assert!(missing.ends_with("Nothing was changed."), "{missing}");
        let itself = problem(&stage, json!([{"kind": "embed", "id": "f", "source": "plan"}]));
        assert!(itself.contains("which is a board itself"), "{itself}");
        // A chat is painted from a feed that only its own surface is given, so an embed would show a page without rows.
        let chat = [
            json!({"op": "open", "surface": "team", "module": "chat"}),
            json!({"kind": "feed", "id": "feed", "source": "team"}),
            json!({"op": "open", "surface": "plan"}),
            json!({"kind": "embed", "id": "f", "source": "team"}),
        ];
        let refused = stage.apply(&chat).unwrap_err();
        assert!(refused.contains("a chat is shown as a surface of its own"), "{refused}");
        let nameless = problem(&stage, json!([{"kind": "embed", "id": "f"}]));
        assert!(nameless.contains("source"), "{nameless}");
        // The source may be opened after the embed that shows it.
        let late = [
            json!({"kind": "embed", "id": "f", "source": "later"}),
            json!({"op": "open", "surface": "later", "module": "kanban"}),
        ];
        assert!(stage.apply(&late).is_ok());
    }

    #[test]
    fn a_surface_that_is_shown_somewhere_cannot_be_closed_alone() {
        let stage = plan();
        let close = json!({"op": "close", "surface": "spend"});
        let alone = problem(&stage, json!([close]));
        assert!(alone.contains("Embed `e` (#2) on `plan` shows surface `spend`, which is not there"), "{alone}");
        let both = stage.apply(&[close, json!({"op": "remove", "surface": "plan", "id": "e"})]).unwrap().stage;
        assert!(both.surface("spend").is_none() && both.surface("plan").unwrap().thing("e").is_none());
    }

    #[test]
    fn every_flat_module_is_composed_and_a_scene_in_space_is_a_frame_that_says_so() {
        for module in modules::ALL.iter().filter(|m| m.name() != HOST) {
            let (_, example) = module.guide().split_once("Example: ").unwrap();
            let mut edits: Vec<Value> = serde_json::from_str(example).unwrap();
            let source = edits[0]["surface"].clone();
            edits.push(json!({"op": "open", "surface": "plan", "module": "board"}));
            edits.push(json!({"kind": "embed", "id": "e", "source": source}));
            let stage = stage(json!(edits));
            let scene = painted(&stage);
            let flat = module.name() != "space";
            assert_eq!(!inside(&scene).is_empty(), flat, "{}", module.name());
            let is_solid = |s: &Shape| matches!(s, Shape::Solid { .. } | Shape::Tube { .. });
            assert!(scene.space.is_none() && !scene.nodes.iter().flat_map(|n| &n.shapes).any(is_solid));
            let says = |s: &Shape| matches!(s, Shape::Text { lines, .. } if lines == &["space · open to see"]);
            assert_eq!(frame(&scene).shapes.iter().any(says), !flat, "{}", module.name());
        }
    }

    #[test]
    fn an_empty_source_is_an_empty_frame_and_a_size_has_a_floor() {
        let edits = json!([
            {"op": "open", "surface": "empty", "module": "chart", "title": "Nothing yet"},
            {"op": "open", "surface": "plan", "module": "board"},
            {"kind": "embed", "id": "e", "source": "empty", "size": [20, 900]},
        ]);
        let scene = painted(&stage(edits));
        assert!(inside(&scene).is_empty());
        assert_eq!([frame(&scene).area.w, frame(&scene).area.h], [LEAST[0], 900.0]);
    }

    /// A sketch with one thing, shown on a board, and the room inside the frame.
    fn sketched(thing: Value) -> (Scene, Rect) {
        let edits = json!([
            {"op": "open", "surface": "draft", "module": "sketch"},
            thing,
            {"op": "open", "surface": "plan", "module": "board"},
            {"kind": "embed", "id": "e", "source": "draft"},
        ]);
        let scene = painted(&stage(edits));
        let outer = Rect::centered(frame(&scene).at, DEFAULT);
        let inner = Rect::new(outer.x + PAD, outer.y + TOP, outer.w - 2.0 * PAD, outer.h - TOP - PAD);
        (scene, inner)
    }

    #[test]
    fn a_source_far_larger_than_the_frame_stays_inside_it() {
        let (scene, inner) = sketched(json!({"kind": "box", "id": "huge", "size": [10000, 10000]}));
        let inside = inside(&scene);
        assert!(!inside.is_empty());
        let room = inner.grow(0.5);
        for node in inside {
            let area = Rect::new(node.at[0] + node.area.x, node.at[1] + node.area.y, node.area.w, node.area.h);
            assert!(room.contains([area.x, area.y]) && room.contains([area.right(), area.bottom()]), "{area:?}");
        }
    }

    #[test]
    fn a_single_straight_line_is_still_shown() {
        let (scene, _) = sketched(json!({"kind": "path", "id": "line", "d": "M0 0 H400"}));
        let inside = inside(&scene);
        assert!(!inside.is_empty());
        assert!(inside.iter().all(|n| n.at.iter().all(|v| v.is_finite()) && !n.shapes.is_empty()));
    }

    #[test]
    fn a_saved_canvas_comes_back_with_its_embeds_and_none_that_shows_nothing() {
        let stage = plan();
        let saved = serde_json::to_string(&stage).unwrap();
        assert_eq!(Stage::load(&saved).unwrap(), stage);
        let mut broken = stage.clone();
        broken.surfaces.retain(|s| s.id != "spend");
        let problem = Stage::load(&serde_json::to_string(&broken).unwrap()).unwrap_err();
        assert!(problem.contains("which is not there"), "{problem}");
    }

    #[test]
    fn the_assistant_reads_what_an_embed_shows_together_with_the_board() {
        let other = json!({"op": "open", "surface": "todo", "module": "kanban", "title": "To do"});
        let stage = plan().apply(&[other, json!({"op": "show", "surfaces": ["plan"]})]).unwrap().stage;
        let text = stage.describe();
        let inside = "\n\nInside `plan` as #2: Surface `spend`: chart \"Spending\", 1 things\n#1 costs series";
        assert!(text.contains(inside), "{text}");
        assert!(text.contains("#2 e embed source:\"spend\""), "{text}");
        assert!(text.ends_with("Not in view: `todo` (kanban \"To do\")"), "{text}");
        // In view by itself, it is described once.
        let both = stage.apply(&[json!({"op": "show", "surfaces": ["plan", "spend"]})]).unwrap().stage;
        assert!(!both.describe().contains("Inside"));
        // A board that is read by itself comes with what it shows as well.
        let alone = stage.told(stage.surface("plan").unwrap());
        assert!(alone.starts_with("Surface `plan`") && alone.contains(inside), "{alone}");
        // Also while its source is in view: nothing else in that text says what the source holds.
        let named = both.told(both.surface("plan").unwrap());
        assert!(named.contains(inside), "{named}");
    }
}
