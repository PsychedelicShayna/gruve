//! What a pointer does to things, beyond dragging one of them: several go together, and some have a handle.
//!
//! A gesture never changes the stage by itself. It becomes the edits the assistant would write for the same wish, so
//! that it is checked, saved, undone and told about like any other change. The page only says where the pointer is.

use serde_json::{Map, Value};

use crate::modules::Gesture;
use crate::stage::{Surface, Thing};

/// The edits a gesture on `id` stands for. `with` are the other things a person pointed at: a move takes them along by
/// the same way. Names that mean nothing here are left out, and so is what cannot go together with `id`.
pub fn edits(surface: &Surface, id: &str, with: &[String], gesture: Gesture) -> Vec<Value> {
    let module = surface.module();
    let others = along(surface, id, with);
    let Gesture::Move(to) = gesture else { return module.gesture(surface, id, gesture) };
    if others.is_empty() {
        return module.gesture(surface, id, gesture);
    }
    let Some(from) = module.anchor(surface, id) else { return vec![] };
    // A whole number, so that things which only move by whole numbers go exactly as far as the rest.
    let by = [(to[0] - from[0]).round(), (to[1] - from[1]).round()];
    let all: Vec<&str> = [id].into_iter().chain(others).collect();
    module.carry_all(surface, &all, by)
}

/// Those of `with` that go along when `id` moves: known here, with a place of their own, and of a kind that can.
pub fn along<'a>(surface: &Surface, id: &str, with: &'a [String]) -> Vec<&'a str> {
    let module = surface.module();
    let mut others: Vec<&str> = Vec::new();
    for other in with.iter().map(String::as_str) {
        let known = other != id && module.anchor(surface, other).is_some() && module.together(surface, id, other);
        if known && !others.contains(&other) {
            others.push(other);
        }
    }
    others
}

/// What a pointer can do with each thing of a surface once it is pointed at. Things without a handle are left out.
pub fn handles(surface: &Surface) -> Map<String, Value> {
    let module = surface.module();
    let handle = |thing: &Thing| Some((thing.id.clone(), module.handle(surface, thing)?.into()));
    surface.things.iter().filter_map(handle).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::stage::{Stage, tests::stage};

    fn at(stage: &Stage, id: &str) -> [f32; 2] {
        stage.current().unwrap().thing(id).unwrap().pos.unwrap()
    }

    /// The stage after a move of `id` by `by`, with `with` pointed at too.
    fn moved(stage: &Stage, id: &str, with: &[&str], by: [f32; 2]) -> Stage {
        let surface = stage.current().unwrap();
        let from = surface.module().anchor(surface, id).unwrap();
        let with: Vec<String> = with.iter().map(ToString::to_string).collect();
        let edits = edits(surface, id, &with, Gesture::Move([from[0] + by[0], from[1] + by[1]]));
        stage.apply(&edits).unwrap().stage
    }

    fn way(before: &Stage, after: &Stage, id: &str) -> [f32; 2] {
        let (a, b) = (at(before, id), at(after, id));
        [b[0] - a[0], b[1] - a[1]]
    }

    fn plan() -> Stage {
        stage(json!([
            {"op": "open", "surface": "plan", "module": "board"},
            {"kind": "card", "id": "a", "title": "Form"},
            {"kind": "card", "id": "b", "title": "Confirm"},
            {"kind": "note", "id": "c", "text": "Budget"},
            {"kind": "card", "id": "d", "title": "Later"},
            {"kind": "link", "id": "ab", "from": "a", "to": "b"},
            {"kind": "group", "id": "g", "title": "Sign-up", "of": ["a", "b"]},
        ]))
    }

    #[test]
    fn things_that_are_pointed_at_go_the_same_way_on_a_board() {
        let before = plan();
        let after = moved(&before, "a", &["b", "c"], [30.0, -40.0]);
        for id in ["a", "b", "c"] {
            assert_eq!(way(&before, &after, id), [30.0, -40.0], "{id}");
        }
        assert_eq!(way(&before, &after, "d"), [0.0, 0.0]);
    }

    #[test]
    fn a_group_and_its_member_move_once() {
        let before = plan();
        let after = moved(&before, "g", &["a", "c"], [50.0, 10.0]);
        for id in ["a", "b", "c"] {
            assert_eq!(way(&before, &after, id), [50.0, 10.0], "{id}");
        }
        // Moving together changes no group, wherever the things end.
        let (a, c) = (at(&before, "a"), at(&before, "c"));
        let over = moved(&before, "c", &["d"], [a[0] - c[0], a[1] - c[1]]);
        assert_eq!(at(&over, "c"), a);
        let group = |stage: &Stage| stage.current().unwrap().thing("g").unwrap().props["of"].clone();
        assert_eq!(group(&over), group(&before));
    }

    #[test]
    fn names_that_mean_nothing_and_the_thing_itself_are_left_out() {
        let before = plan();
        let after = moved(&before, "a", &["nobody", "a", "c", "c", "ab"], [10.0, 0.0]);
        assert_eq!([way(&before, &after, "a"), way(&before, &after, "c")], [[10.0, 0.0]; 2]);
        assert_eq!(way(&before, &after, "b"), [0.0, 0.0]);
        // A link that is pointed at cannot go along, so a card dragged with it is dropped like one alone.
        let surface = before.current().unwrap();
        let inside = surface.module().anchor(surface, "g").unwrap();
        let alone = edits(surface, "d", &["ab".into()], Gesture::Move(inside));
        assert_eq!(alone, surface.module().gesture(surface, "d", Gesture::Move(inside)));
        assert!(alone.len() > 1);
        // With nothing else that can go along, it is the drag of one thing.
        let surface = before.current().unwrap();
        let alone = edits(surface, "a", &["nobody".into()], Gesture::Move([5.0, 5.0]));
        assert_eq!(alone, surface.module().gesture(surface, "a", Gesture::Move([5.0, 5.0])));
    }

    #[test]
    fn tasks_go_together_and_a_column_does_not_take_them_out_of_it() {
        let before = stage(json!([
            {"op": "open", "surface": "s", "module": "kanban"},
            {"kind": "column", "id": "todo", "title": "To do"},
            {"kind": "column", "id": "done", "title": "Done"},
            {"kind": "task", "id": "a", "column": "todo", "title": "A"},
            {"kind": "task", "id": "b", "column": "todo", "title": "B"},
            {"kind": "task", "id": "c", "column": "todo", "title": "C"},
        ]));
        let across = at(&before, "done")[0] - at(&before, "todo")[0];
        let after = moved(&before, "a", &["b", "todo"], [across, 0.0]);
        let column = |stage: &Stage, id: &str| stage.current().unwrap().thing(id).unwrap().text("column").to_owned();
        assert_eq!([column(&after, "a"), column(&after, "b"), column(&after, "c")], ["done", "done", "todo"]);
        assert!(at(&after, "a")[1] < at(&after, "b")[1]);
        assert_eq!(at(&after, "todo"), at(&before, "todo"));
        // A column that is dragged leaves the tasks that are pointed at where they are: they come with their column.
        let after = moved(&before, "todo", &["a"], [across + 40.0, 0.0]);
        assert_eq!(column(&after, "a"), "todo");
        assert!(at(&after, "todo")[0] > at(&after, "done")[0]);
    }

    #[test]
    fn shapes_of_a_sketch_and_their_parts_go_exactly_as_far() {
        let before = stage(json!([
            {"op": "open", "surface": "s", "module": "sketch"},
            {"kind": "box", "id": "house", "at": [400, 380], "size": [300, 220]},
            {"kind": "path", "id": "roof", "on": "house", "d": "M230 270 L400 140 L570 270 Z"},
            {"kind": "oval", "id": "sun", "at": [900, 150], "size": [120, 120]},
            {"kind": "text", "id": "word", "text": "south", "at": [900, 300]},
        ]));
        let after = moved(&before, "sun", &["house", "roof"], [12.4, -7.6]);
        for id in ["sun", "house", "roof"] {
            assert_eq!(way(&before, &after, id), [12.0, -8.0], "{id}");
        }
        assert_eq!(way(&before, &after, "word"), [0.0, 0.0]);
    }

    #[test]
    fn only_what_a_pointer_can_take_has_a_handle() {
        let board = plan().apply(&[
            json!({"op": "open", "surface": "spend", "module": "chart"}),
            json!({"kind": "series", "id": "costs", "as": "donut", "values": {"Rent": 900, "Food": 400}}),
            json!({"op": "open", "surface": "plan"}),
            json!({"kind": "embed", "id": "e", "source": "spend"}),
            json!({"kind": "group", "id": "empty", "of": []}),
        ]);
        let board = board.unwrap().stage;
        assert_eq!(Value::from(handles(board.surface("plan").unwrap())), json!({"g": "move", "e": "size"}));
        assert!(handles(board.surface("spend").unwrap()).is_empty());
        let sketch = stage(json!([
            {"op": "open", "surface": "s", "module": "sketch"},
            {"kind": "box", "id": "b", "at": [0, 0]},
            {"kind": "oval", "id": "o", "at": [300, 0]},
            {"kind": "text", "id": "t", "text": "hello", "at": [0, 200]},
            {"kind": "arrow", "id": "bo", "from": "b", "to": "o"},
        ]));
        assert_eq!(Value::from(handles(sketch.current().unwrap())), json!({"b": "size", "o": "size"}));
    }
}
