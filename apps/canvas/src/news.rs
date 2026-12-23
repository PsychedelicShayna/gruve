//! What changed on the canvas behind the assistant's back, in words.

use crate::stage::{Stage, Surface};

/// Above this many changes on one surface, describing it anew is shorter and clearer.
const MANY: usize = 8;

/// The differences between the stage the assistant knows and the one there is.
pub fn since(known: Option<&Stage>, now: &Stage) -> Vec<String> {
    let Some(known) = known else {
        // An empty canvas goes without saying.
        return if now.surfaces.is_empty() { vec![] } else { vec![now.describe()] };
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
            Some(old) => news.extend(changes(old, surface)),
        }
    }
    if known.shown != now.shown {
        let names: Vec<_> = now.shown.iter().map(|id| format!("`{id}`")).collect();
        news.push(format!("Now in view: {}.", if names.is_empty() { "nothing".into() } else { names.join(", ") }));
    }
    news
}

fn changes(old: &Surface, new: &Surface) -> Vec<String> {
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
    for thing in &new.things {
        match old.thing(&thing.id) {
            Some(before) if before == thing => {}
            Some(before) if before.kind == thing.kind && before.props == thing.props => {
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
    learned.surfaces.retain(|s| after.surface(&s.id).is_some() || before.surface(&s.id).is_none());
    for surface in &after.surfaces {
        let previous = before.surface(&surface.id);
        if previous == Some(surface) {
            continue;
        }
        let Some(target) = learned.surfaces.iter_mut().find(|s| s.id == surface.id) else {
            learned.surfaces.push(surface.clone());
            continue;
        };
        target.title.clone_from(&surface.title);
        target.options.clone_from(&surface.options);
        target.things.retain(|t| surface.thing(&t.id).is_some() || previous.is_none_or(|p| p.thing(&t.id).is_none()));
        for thing in &surface.things {
            if previous.and_then(|p| p.thing(&thing.id)) == Some(thing) {
                continue;
            }
            match target.things.iter_mut().find(|t| t.id == thing.id) {
                Some(old) => old.clone_from(thing),
                None => target.things.push(thing.clone()),
            }
        }
    }
    if before.shown != after.shown {
        learned.shown.clone_from(&after.shown);
    }
    learned
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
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
    fn a_new_assistant_hears_everything_and_an_empty_canvas_is_silent() {
        assert_eq!(since(None, &board()), [board().describe()]);
        assert!(since(None, &Stage::default()).is_empty());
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
