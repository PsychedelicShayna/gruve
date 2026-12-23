//! What changed on the canvas behind the assistant's back, in words.

use serde_json::{Map, Value, json};

use crate::stage::{Stage, Surface, Thing, same};

/// Above this many changes on one surface, describing it anew is shorter and clearer.
const MANY: usize = 8;

/// The differences between the stage the assistant knows and the one there is. `held` are the surfaces and ids of what a
/// person has dragged in the meantime.
pub fn since(known: Option<&Stage>, now: &Stage, held: &[(String, String)]) -> Vec<String> {
    let Some(known) = known else {
        return vec![now.describe()];
    };
    let mut news = Vec::new();
    for surface in &known.surfaces {
        if now.surface(&surface.id).is_none() {
            news.push(format!("The person closed surface `{}`.", surface.id));
        }
    }
    for surface in &now.surfaces {
        match known.surface(&surface.id) {
            None => news.push(format!("New to you. {}", surface.describe())),
            Some(old) => {
                let held: Vec<_> = held.iter().filter(|(on, _)| *on == surface.id).map(|(_, id)| id.as_str()).collect();
                news.extend(changes(old, surface, &held));
            }
        }
    }
    news
}

fn changes(old: &Surface, new: &Surface, held: &[&str]) -> Vec<String> {
    let on = &new.id;
    let mut changes = Vec::new();
    if (&old.title, &old.options) != (&new.title, &new.options) {
        changes.push(format!("The person changed the settings of `{on}`: {}", new.describe_head()));
    }
    for thing in &old.things {
        if new.thing(&thing.id).is_none() {
            changes.push(format!("The person removed #{} `{}` from `{on}`.", thing.n, thing.id));
        }
    }
    let shifted = new.module().shifted(old, new, held);
    for thing in &new.things {
        match old.thing(&thing.id) {
            Some(before) if before == thing => {}
            Some(before) if *before == Thing { pos: before.pos, ..thing.clone() } => {
                if shifted.contains(&thing.id.as_str()) {
                    continue;
                }
                let [x, y] = thing.pos.unwrap_or_default();
                changes.push(format!("The person moved #{} `{}` on `{on}` to [{x:.0},{y:.0}].", thing.n, thing.id));
            }
            Some(_) => changes.push(format!("The person changed on `{on}`: {}", new.describe_thing(thing))),
            None => changes.push(format!("The person added on `{on}`: {}", new.describe_thing(thing))),
        }
    }
    if changes.len() > MANY {
        return vec![format!("The person changed much of this. {}", new.describe())];
    }
    changes
}

/// What the assistant knows after its own edits turned `before` into `after`: those edits, but nothing else that was
/// different from what it knew.
pub fn learn(known: &Stage, before: &Stage, after: &Stage) -> Stage {
    let mut learned = known.clone();
    if before.shown != after.shown {
        learned.shown.clone_from(&after.shown);
    }
    learned.surfaces.retain(|s| after.surface(&s.id).is_some() || before.surface(&s.id).is_none());
    for surface in &after.surfaces {
        let previous = before.surface(&surface.id);
        if previous == Some(surface) {
            continue;
        }
        let target = learned.surfaces.iter_mut().find(|s| s.id == surface.id);
        let Some(previous) = previous else {
            learned.surfaces.retain(|s| s.id != surface.id);
            learned.surfaces.push(surface.clone());
            continue;
        };
        // It edits something it has not heard about yet, which stays news.
        let Some(target) = target else { continue };
        if previous.title != surface.title {
            target.title.clone_from(&surface.title);
        }
        carry(&mut target.options, &previous.options, &surface.options);
        target.things.retain(|t| surface.thing(&t.id).is_some() || previous.thing(&t.id).is_none());
        for thing in &surface.things {
            let earlier = previous.thing(&thing.id);
            if earlier == Some(thing) {
                continue;
            }
            match (target.things.iter_mut().find(|t| t.id == thing.id), earlier) {
                // The person may have changed something else about it, such as its place.
                (Some(old), Some(earlier)) if (&old.kind, old.n) == (&thing.kind, thing.n) => {
                    carry(&mut old.props, &earlier.props, &thing.props);
                    if earlier.pos != thing.pos {
                        old.pos = thing.pos;
                    }
                }
                (Some(old), _) => old.clone_from(thing),
                (None, None) => target.things.push(thing.clone()),
                (None, Some(_)) => {}
            }
        }
    }
    learned
}

/// Repeats on `target` what changed from `before` to `after`.
fn carry(target: &mut Map<String, Value>, before: &Map<String, Value>, after: &Map<String, Value>) {
    let differs = |key: &&String| match (before.get(*key), after.get(*key)) {
        (Some(before), Some(after)) => !same(before, after),
        (before, after) => before.is_some() || after.is_some(),
    };
    for key in before.keys().chain(after.keys()).filter(differs) {
        match (target.get_mut(key), before.get(key), after.get(key)) {
            // Of the values of a chart, the assistant may have changed one and the person another.
            (Some(Value::Object(known)), Some(Value::Object(before)), Some(Value::Object(after)))
                if !same(&json!(known), &json!(before)) =>
            {
                carry(known, before, after);
                let order = |of: &Map<String, Value>, other: &Map<String, Value>| {
                    of.keys().filter(|key| other.contains_key(*key)).cloned().collect::<Vec<_>>()
                };
                if order(before, after) != order(after, before) {
                    let mut old = std::mem::take(known);
                    known.extend(after.keys().filter_map(|key| old.shift_remove_entry(key)));
                    known.append(&mut old);
                }
            }
            (_, _, Some(value)) => drop(target.insert(key.clone(), value.clone())),
            (_, _, None) => drop(target.shift_remove(key)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn since(known: Option<&Stage>, now: &Stage) -> Vec<String> {
        super::since(known, now, &[])
    }

    use crate::stage::tests::stage;

    fn board() -> Stage {
        stage(json!([
            {"op": "open", "surface": "s", "module": "board", "title": "Plan"},
            {"kind": "note", "id": "a", "text": "a"},
            {"kind": "note", "id": "b", "text": "b"},
        ]))
    }

    fn after(stage: &Stage, edit: Value) -> Stage {
        stage.apply(&[edit]).unwrap().stage
    }

    #[test]
    fn a_new_assistant_hears_everything() {
        assert_eq!(since(None, &board()), [board().describe()]);
        assert_eq!(since(None, &Stage::default()), ["The canvas is empty."]);
        assert!(since(Some(&board()), &board()).is_empty());
    }

    #[test]
    fn small_changes_are_told_one_by_one() {
        let now = after(
            &after(&board(), json!({"op": "set", "id": "a", "at": [500, 40]})),
            json!({"op": "remove", "id": "b"}),
        );
        assert_eq!(
            since(Some(&board()), &now),
            ["The person removed #2 `b` from `s`.", "The person moved #1 `a` on `s` to [500,40]."]
        );
        let now = after(&board(), json!({"op": "set", "id": "a", "color": "rose"}));
        assert!(since(Some(&board()), &now)[0].contains("changed on `s`: #1 a note text:\"a\" color:\"rose\""));
    }

    #[test]
    fn another_order_of_the_values_is_news_unless_the_assistant_chose_it() {
        let with =
            |stage: &Stage, values: Value| after(stage, json!({"kind": "series", "id": "sold", "values": values}));
        let known =
            with(&stage(json!([{"op": "open", "surface": "s", "module": "chart"}])), json!({"Jan": 1, "Feb": 2}));
        let turned = with(&known, json!({"Feb": 2, "Jan": 1}));
        assert!(since(Some(&known), &turned)[0].contains(r#"values:{"Feb":2,"Jan":1}"#));
        let learned = learn(&known, &known, &turned);
        assert!(since(Some(&learned), &turned).is_empty());
        // Undoing it brings the old order back, and that is news again.
        assert!(since(Some(&learned), &known)[0].contains(r#"values:{"Jan":1,"Feb":2}"#));
    }

    #[test]
    fn a_value_the_person_changed_is_news_when_the_assistant_changes_another() {
        let set = |stage: &Stage, values: Value| after(stage, json!({"op": "set", "id": "sold", "values": values}));
        let known = stage(json!([
            {"op": "open", "surface": "s", "module": "chart"},
            {"kind": "series", "id": "sold", "values": {"Jan": 80, "Feb": 7, "March": 4}},
        ]));
        let corrected = set(&known, json!({"Jan": 12}));
        let painted = set(&corrected, json!({"March": 50, "April": 9, "Feb": null}));
        let learned = learn(&known, &corrected, &painted);
        assert!(since(Some(&learned), &painted)[0].contains(r#"values:{"Jan":12,"March":50,"April":9}"#));
        // Nothing else is: without the correction, there is no news.
        assert!(since(Some(&learned), &set(&painted, json!({"Jan": 80}))).is_empty());
        // An order that the assistant chose is known, also beside a correction.
        let turned =
            after(&corrected, json!({"kind": "series", "id": "sold", "values": {"March": 4, "Feb": 7, "Jan": 12}}));
        let learned = learn(&known, &corrected, &turned);
        assert!(since(Some(&learned), &set(&turned, json!({"Jan": 80}))).is_empty());
    }

    #[test]
    fn many_changes_become_one_description() {
        let edits: Vec<Value> = (0..20).map(|i| json!({"kind": "note", "text": i})).collect();
        let now = board().apply(&edits).unwrap().stage;
        let news = since(Some(&board()), &now);
        assert_eq!(news.len(), 1);
        assert!(news[0].contains("22 things"));
    }

    #[test]
    fn the_assistants_own_edits_are_no_news_but_the_persons_still_are() {
        let known = board();
        let moved_by_person = after(&known, json!({"op": "set", "id": "a", "at": [900, 0]}));
        let painted = after(&moved_by_person, json!({"kind": "note", "id": "c", "text": "c"}));
        let painted = after(&painted, json!({"op": "remove", "id": "b"}));
        let known = learn(&known, &moved_by_person, &painted);
        assert_eq!(since(Some(&known), &painted), ["The person moved #1 `a` on `s` to [900,0]."]);
        // Also if the assistant changes something else about the same thing.
        let coloured = after(&painted, json!({"op": "set", "id": "a", "color": "sky"}));
        let known = learn(&known, &painted, &coloured);
        assert_eq!(since(Some(&known), &coloured), ["The person moved #1 `a` on `s` to [900,0]."]);
    }

    #[test]
    fn opened_and_closed_surfaces_are_learned() {
        let before = board();
        let opened = after(&before, json!({"op": "open", "surface": "t", "module": "board"}));
        assert!(since(Some(&learn(&before, &before, &opened)), &opened).is_empty());
        let closed = after(&opened, json!({"op": "close", "surface": "s"}));
        assert!(since(Some(&learn(&opened, &opened, &closed)), &closed).is_empty());
        assert_eq!(since(Some(&opened), &closed), ["The person closed surface `s`."]);
    }
}
