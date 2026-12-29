//! Embeds: a board shows another surface among its cards.
//!
//! A surface keeps one module. Kinds mix by reference: an `embed` on a board names a source surface, and whenever the
//! board is painted the source is painted with it. Nothing of the source is copied into the board, so what it shows
//! cannot go stale.

use serde_json::Value;

use crate::schema::{Field, Kind, Type};
use crate::stage::{Stage, Surface, Thing};

/// The module whose surfaces hold embeds. It cannot be a source, so nothing is ever nested and nothing goes in a circle.
const HOST: &str = "board";

const DEFAULT: [f32; 2] = [640.0, 360.0];
/// Never smaller, so that the frame stays an easy target.
const LEAST: [f32; 2] = [200.0, 140.0];

pub const KIND: Kind = Kind {
    name: "embed",
    about: "another surface, such as a chart, shown here and kept up to date; it is one thing with one number",
    fields: &[
        Field::new("source", Type::Text).required().about("the id of the surface to show; not a board"),
        Field::new("size", Type::Size).about("[width, height], 640 by 360 if left out"),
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

/// The embeds on a surface, each with the id of the surface it shows.
pub fn sources(surface: &Surface) -> impl Iterator<Item = (&Thing, &str)> {
    let embeds = surface.things.iter().filter(|t| surface.module == HOST && t.kind == KIND.name);
    embeds.map(|t| (t, t.text("source")))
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
                Some(_) => {}
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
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

    fn problem(stage: &Stage, edits: serde_json::Value) -> String {
        stage.apply(edits.as_array().unwrap()).unwrap_err()
    }

    #[test]
    fn an_embed_needs_a_source_that_is_there_and_is_no_board() {
        let stage = plan();
        let missing = problem(&stage, json!([{"kind": "embed", "id": "f", "source": "nowhere"}]));
        assert!(missing.contains("shows surface `nowhere`, which is not there"), "{missing}");
        assert!(missing.ends_with("Nothing was changed."), "{missing}");
        let itself = problem(&stage, json!([{"kind": "embed", "id": "f", "source": "plan"}]));
        assert!(itself.contains("which is a board itself"), "{itself}");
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
    fn a_saved_canvas_comes_back_with_its_embeds_and_none_that_shows_nothing() {
        let stage = plan();
        let saved = serde_json::to_string(&stage).unwrap();
        assert_eq!(Stage::load(&saved).unwrap(), stage);
        let mut broken = stage.clone();
        broken.surfaces.retain(|s| s.id != "spend");
        let problem = Stage::load(&serde_json::to_string(&broken).unwrap()).unwrap_err();
        assert!(problem.contains("which is not there"), "{problem}");
    }
}
