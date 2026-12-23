//! A kanban board: tasks in columns, for plans that are carried out rather than drawn.
//!
//! A task's place is its column and its order there. Both are read from where it was last put, so a rough drag, "move 4 to
//! done" and "put 6 above 2" all end in the same tidy layout.

use serde_json::{Value, json};

use super::{Gesture, Module};
use crate::scene::{Enter, Node, Rect, Scene, Shape};
use crate::schema::{Field, Kind, Place, Type};
use crate::stage::{Surface, Thing};
use crate::text::{self, Style};

const HEAD: Style = Style::body(19.0, 680);
const TITLE: Style = Style::body(17.0, 600);
const TEXT: Style = Style::body(15.0, 420);
const SMALL: Style = Style::body(14.0, 560);
const LEADING: f32 = 1.35;

const WIDTH: f32 = 306.0;
const COLUMN_GAP: f32 = 22.0;
const PAD: f32 = 14.0;
const HEAD_HIGH: f32 = 54.0;
const TASK_PAD: f32 = 16.0;
const TASK_GAP: f32 = 12.0;
/// Even an empty column is a target that is easy to hit.
const LEAST_HIGH: f32 = 230.0;

const KINDS: &[Kind] = &[
    Kind {
        name: "column",
        about: "a stage that tasks go through",
        fields: &[
            Field::new("title", Type::Text).required(),
            Field::new("color", Type::Color),
            Field::new("limit", Type::Number).about("how many tasks it should hold at most"),
            Field::new("done", Type::Choice(&["yes", "no"])).about("its tasks are finished"),
            Field::new("at", Type::Place).about("left of or right of another column"),
        ],
    },
    Kind {
        name: "task",
        about: "something to do; it is removed along with its column",
        fields: &[
            Field::new("title", Type::Text).required(),
            Field::new("column", Type::Ref).required(),
            Field::new("text", Type::Text),
            Field::new("who", Type::Text),
            Field::new("due", Type::Text).about("in words, such as Friday"),
            Field::new("color", Type::Color),
            Field::new("at", Type::Place).about("above or below another task; at the end if left out"),
        ],
    },
];

pub struct Kanban;

impl Module for Kanban {
    fn name(&self) -> &'static str {
        "kanban"
    }

    fn purpose(&self) -> &'static str {
        "work in progress: to-do lists, who does what, what is stuck and what is done"
    }

    fn kinds(&self) -> &'static [Kind] {
        KINDS
    }

    fn guide(&self) -> &'static str {
        "Move a task with `set` and its new `column`. Three or four columns are enough. A plain to-do list needs only two.\n\
         Example: [{\"op\":\"open\",\"surface\":\"move\",\"module\":\"kanban\",\"title\":\"Moving house\"},\
         {\"kind\":\"column\",\"id\":\"todo\",\"title\":\"To do\"},\
         {\"kind\":\"column\",\"id\":\"doing\",\"title\":\"Doing\",\"color\":\"amber\",\"limit\":2},\
         {\"kind\":\"column\",\"id\":\"done\",\"title\":\"Done\",\"color\":\"leaf\",\"done\":\"yes\"},\
         {\"kind\":\"task\",\"id\":\"van\",\"column\":\"todo\",\"title\":\"Book a van\",\"due\":\"Friday\"},\
         {\"kind\":\"task\",\"id\":\"boxes\",\"column\":\"doing\",\"title\":\"Pack the kitchen\",\"who\":\"Sam\"}]"
    }

    fn settle(&self, surface: &mut Surface) -> Result<(), String> {
        for task in surface.things.iter().filter(|t| t.kind == "task") {
            if surface.thing(task.text("column")).is_some_and(|c| c.kind != "column") {
                return Err(format!(
                    "`column` of task `{}` must name a column, not `{}`",
                    task.id,
                    task.text("column")
                ));
            }
        }
        follow_neighbours(surface);
        arrange(surface);
        surface.things.iter_mut().for_each(|t| drop(t.props.shift_remove("at")));
        Ok(())
    }

    fn paint(&self, surface: &Surface) -> Scene {
        let of_kind = |kind: &'static str| surface.things.iter().filter(move |t| t.kind == kind);
        let mut nodes = Vec::new();
        for column in of_kind("column") {
            let count = of_kind("task").filter(|t| t.text("column") == column.id).count();
            nodes.extend(area(surface, column).map(|area| paint_column(column, area, count)));
        }
        let finished = |t: &Thing| surface.thing(t.text("column")).is_some_and(|c| c.text("done") == "yes");
        nodes.extend(of_kind("task").filter_map(|t| Some(paint_task(t, t.pos?, finished(t)))));
        let bounds = Rect::around(of_kind("column").filter_map(|c| area(surface, c))).unwrap_or_default();
        Scene { bounds, dots: false, nodes, space: None }
    }

    /// Dropping a task anywhere over a column, or below it, puts it there.
    fn gesture(&self, surface: &Surface, id: &str, gesture: Gesture) -> Vec<Value> {
        let Gesture::Move(to) = gesture;
        if surface.thing(id).is_none_or(|t| t.kind != "task") {
            return vec![];
        }
        let away = |c: &Thing| c.pos.map_or(f32::MAX, |p| (p[0] - to[0]).abs());
        let columns = surface.things.iter().filter(|t| t.kind == "column");
        let nearest = columns.min_by(|a, b| away(a).total_cmp(&away(b)));
        nearest.map(|column| json!({"op": "set", "id": id, "column": column.id, "at": to})).into_iter().collect()
    }
}

fn place_of(thing: &Thing) -> Option<Place> {
    thing.props.get("at").and_then(Place::parse)
}

/// "Above 2" also means the column of 2, whatever column the task had before.
fn follow_neighbours(surface: &mut Surface) {
    for i in 0..surface.things.len() {
        let thing = &surface.things[i];
        if thing.kind != "task" {
            continue;
        }
        let column = place_of(thing).and_then(|place| {
            let neighbour = surface.thing(place.neighbours().first()?)?;
            Some(if neighbour.kind == "column" { neighbour.id.clone() } else { neighbour.text("column").to_owned() })
        });
        if let Some(column) = column {
            surface.things[i].props.insert("column".into(), json!(column));
        }
    }
}

/// Orders columns and tasks by where they were, or were asked to be, and gives everything its exact place.
fn arrange(surface: &mut Surface) {
    let columns: Vec<&Thing> = surface.things.iter().filter(|t| t.kind == "column").collect();
    let columns = in_order(&columns, 0, |c| c.pos);
    let mut places: Vec<(String, [f32; 2])> = Vec::new();
    for (i, column) in columns.iter().enumerate() {
        let x = i as f32 * (WIDTH + COLUMN_GAP) + WIDTH / 2.0;
        places.push((column.id.clone(), [x, 0.0]));
        let tasks: Vec<&Thing> =
            surface.things.iter().filter(|t| t.kind == "task" && t.text("column") == column.id).collect();
        // A task that comes from another column has no place in this one yet, so it goes to the end.
        let before = column.pos.map(|p| p[0]);
        let tasks = in_order(&tasks, 1, |t| t.pos.filter(|p| before.is_none_or(|x| (p[0] - x).abs() < WIDTH / 2.0)));
        let mut top = HEAD_HIGH;
        for task in tasks {
            let high = measure(task).high;
            places.push((task.id.clone(), [x, top + high / 2.0]));
            top += high + TASK_GAP;
        }
    }
    for (id, pos) in places {
        if let Some(thing) = surface.things.iter_mut().find(|t| t.id == id) {
            thing.pos = Some(pos);
        }
    }
}

/// Sorts things by their place along one axis. What has none keeps its order at the end, and what asked for a place beside
/// another thing goes there.
fn in_order<'a>(things: &[&'a Thing], axis: usize, pos: impl Fn(&Thing) -> Option<[f32; 2]>) -> Vec<&'a Thing> {
    let key = |t: &Thing| match place_of(t) {
        Some(Place::Point(point)) => point[axis],
        _ => pos(t).map_or(f32::MAX, |p| p[axis]),
    };
    let beside = |t: &Thing| match place_of(t) {
        Some(Place::Beside(id, direction)) if things.iter().any(|o| o.id == id && o.id != t.id) => {
            Some((id, direction[axis] > 0.0 || direction[1 - axis] > 0.0))
        }
        Some(Place::Between(id, _)) if things.iter().any(|o| o.id == id && o.id != t.id) => Some((id, true)),
        _ => None,
    };
    let (asking, mut sorted): (Vec<&Thing>, Vec<&Thing>) = things.iter().partition(|t| beside(t).is_some());
    sorted.sort_by(|a, b| key(a).total_cmp(&key(b)));
    // One request may name a thing that is itself still to be placed.
    let mut asking = asking;
    while !asking.is_empty() {
        let ready = asking.iter().position(|t| beside(t).is_some_and(|(id, _)| sorted.iter().any(|s| s.id == id)));
        let thing = asking.remove(ready.unwrap_or(0));
        let place =
            beside(thing).and_then(|(id, after)| Some(sorted.iter().position(|s| s.id == id)? + usize::from(after)));
        sorted.insert(place.unwrap_or(sorted.len()), thing);
    }
    sorted
}

/// The panel of a column, which is as tall as the fullest one.
fn area(surface: &Surface, column: &Thing) -> Option<Rect> {
    let tasks = surface.things.iter().filter(|t| t.kind == "task");
    let bottom = tasks.filter_map(|t| Some(t.pos?[1] + measure(t).high / 2.0)).fold(LEAST_HIGH - PAD, f32::max);
    Some(Rect::new(column.pos?[0] - WIDTH / 2.0, 0.0, WIDTH, bottom + PAD))
}

struct Measured {
    title: Vec<String>,
    body: Vec<String>,
    /// The line with the person and the date, if there is one.
    foot: bool,
    high: f32,
}

fn measure(task: &Thing) -> Measured {
    let room = WIDTH - 2.0 * PAD - 2.0 * TASK_PAD;
    let title = text::wrap(task.text("title"), TITLE, room);
    let body = if task.text("text").is_empty() { vec![] } else { text::wrap(task.text("text"), TEXT, room) };
    let foot = !task.text("who").is_empty() || !task.text("due").is_empty();
    let mut high = 2.0 * TASK_PAD - 4.0 + title.len() as f32 * TITLE.size * LEADING;
    high += body.len() as f32 * TEXT.size * LEADING + if body.is_empty() { 0.0 } else { 4.0 };
    high += if foot { 34.0 } else { 0.0 };
    Measured { title, body, foot, high }
}

fn paint_column(column: &Thing, area: Rect, count: usize) -> Node {
    let color = column.text("color");
    let limit = column.props.get("limit").and_then(Value::as_f64);
    let over = limit.is_some_and(|limit| count as f64 > limit);
    let (tint, ink) = match color {
        "" | "ink" => ("ink/6".to_owned(), "ink".to_owned()),
        color => (format!("{color}/9"), format!("{color}-ink")),
    };
    let tally = limit.map_or(count.to_string(), |limit| format!("{count} of {limit}"));
    let tally_wide = text::width(&tally, SMALL);
    let title = text::clip(column.text("title"), HEAD, WIDTH - 60.0 - tally_wide);
    let shapes = vec![
        Shape::Rect {
            rect: Rect::new(0.0, 0.0, area.w, area.h),
            r: 22.0,
            fill: Some(tint),
            stroke: over.then(|| "rose".to_owned()),
            width: 2.0,
            lift: false,
        },
        Shape::text([PAD + 8.0, 15.0], vec![title], HEAD, LEADING, ink),
        Shape::text(
            [WIDTH - PAD - 8.0 - tally_wide, 18.0],
            vec![tally],
            SMALL,
            LEADING,
            if over { "rose-ink" } else { "ink/60" },
        ),
    ];
    Node {
        key: column.id.clone(),
        thing: Some(column.id.clone()),
        part: None,
        n: Some(column.n),
        at: [area.x, area.y],
        area: Rect::new(0.0, 0.0, area.w, area.h),
        drag: false,
        enter: Enter::Fade,
        shapes,
    }
}

fn paint_task(task: &Thing, at: [f32; 2], finished: bool) -> Node {
    let Measured { title, body, foot, high } = measure(task);
    let rect = Rect::centered([0.0, 0.0], [WIDTH - 2.0 * PAD, high]);
    let color = task.text("color");
    let tinted = !matches!(color, "" | "ink");
    let left = rect.x + TASK_PAD;
    let mut top = rect.y + TASK_PAD - 2.0;
    let mut shapes = vec![Shape::Rect {
        rect,
        r: 14.0,
        fill: Some("panel".into()),
        stroke: Some(if tinted { format!("{color}/70") } else { "ink/16".into() }),
        width: if tinted { 2.0 } else { 1.25 },
        lift: !finished,
    }];
    let strength = if finished { "ink/50" } else { "ink" };
    shapes.push(Shape::text([left, top], title.clone(), TITLE, LEADING, strength));
    top += title.len() as f32 * TITLE.size * LEADING;
    if !body.is_empty() {
        shapes.push(Shape::text(
            [left, top + 4.0],
            body.clone(),
            TEXT,
            LEADING,
            if finished { "ink/40" } else { "ink/70" },
        ));
    }
    if foot {
        let row = rect.bottom() - TASK_PAD - 20.0;
        let who = text::clip(task.text("who"), SMALL, 120.0);
        if !who.is_empty() {
            let wide = text::width(&who, SMALL) + 20.0;
            shapes.push(Shape::Rect {
                rect: Rect::new(left, row - 2.0, wide, 25.0),
                r: 12.5,
                fill: Some(person_color(&who, finished)),
                stroke: None,
                width: 0.0,
                lift: false,
            });
            shapes.push(Shape::text([left + 10.0, row + 1.0], vec![who], SMALL, LEADING, "on-color"));
        }
        let due = text::clip(task.text("due"), SMALL, 110.0);
        if !due.is_empty() {
            let at = [rect.right() - TASK_PAD - text::width(&due, SMALL), row + 1.0];
            shapes.push(Shape::text(at, vec![due], SMALL, LEADING, if finished { "ink/40" } else { "ink/75" }));
        }
    }
    Node {
        key: task.id.clone(),
        thing: Some(task.id.clone()),
        part: None,
        n: Some(task.n),
        at,
        area: rect,
        drag: true,
        enter: Enter::Pop,
        shapes,
    }
}

/// The same person has the same colour everywhere.
fn person_color(name: &str, finished: bool) -> String {
    const COLORS: &[&str] = &["sky", "coral", "leaf", "violet", "amber", "teal", "orchid", "rose"];
    let sum = name.to_lowercase().bytes().fold(7usize, |sum, b| sum.wrapping_mul(31).wrapping_add(b.into()));
    let color = COLORS[sum % COLORS.len()];
    if finished { format!("{color}/45") } else { color.to_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stage::{Stage, tests::stage};

    fn plan() -> Stage {
        stage(json!([
            {"op": "open", "surface": "s", "module": "kanban"},
            {"kind": "column", "id": "todo", "title": "To do"},
            {"kind": "column", "id": "done", "title": "Done", "done": "yes"},
            {"kind": "task", "id": "a", "column": "todo", "title": "A"},
            {"kind": "task", "id": "b", "column": "todo", "title": "B"},
            {"kind": "task", "id": "c", "column": "todo", "title": "C"},
            {"kind": "task", "id": "d", "column": "done", "title": "D"},
        ]))
    }

    fn after(stage: &Stage, edits: Value) -> Stage {
        stage.apply(edits.as_array().unwrap()).unwrap().stage
    }

    /// The tasks of a column from top to bottom.
    fn order(stage: &Stage, column: &str) -> String {
        let surface = stage.current().unwrap();
        let mut tasks: Vec<_> = surface.things.iter().filter(|t| t.text("column") == column).collect();
        let x = surface.thing(column).unwrap().pos.unwrap()[0];
        assert!(tasks.iter().all(|t| t.pos.unwrap()[0] == x && !t.props.contains_key("at")));
        tasks.sort_by(|a, b| a.pos.unwrap()[1].total_cmp(&b.pos.unwrap()[1]));
        tasks.iter().map(|t| t.id.as_str()).collect()
    }

    #[test]
    fn a_task_changes_columns_and_goes_to_the_end() {
        let stage = after(&plan(), json!([{"op": "set", "id": "a", "column": "done"}]));
        assert_eq!([order(&stage, "todo"), order(&stage, "done")], ["bc", "da"]);
    }

    #[test]
    fn a_place_beside_another_task_brings_its_column() {
        let stage = after(&plan(), json!([{"op": "set", "id": "c", "at": "above a"}]));
        assert_eq!(order(&stage, "todo"), "cab");
        let stage = after(&stage, json!([{"op": "set", "id": "b", "at": "above d"}]));
        assert_eq!([order(&stage, "todo"), order(&stage, "done")], ["ca", "bd"]);
        let new = json!({"kind": "task", "id": "e", "column": "todo", "title": "E", "at": "below c"});
        assert_eq!(order(&after(&stage, json!([new])), "todo"), "cea");
    }

    #[test]
    fn a_rough_drop_finds_the_column_and_the_order() {
        let stage = plan();
        let surface = stage.current().unwrap();
        let [x, y] = surface.thing("d").unwrap().pos.unwrap();
        let drop = |to| after(&stage, Value::Array(Kanban.gesture(surface, "b", Gesture::Move(to))));
        assert_eq!(order(&drop([x + 90.0, y - 20.0]), "done"), "bd");
        assert_eq!(order(&drop([x + 900.0, y + 5000.0]), "done"), "db");
        assert!(Kanban.gesture(surface, "todo", Gesture::Move([0.0, 0.0])).is_empty());
    }

    #[test]
    fn the_order_survives_new_and_moved_columns() {
        let stage = after(&plan(), json!([{"op": "set", "id": "c", "at": "above a"}]));
        let stage = after(&stage, json!([{"kind": "column", "id": "idea", "title": "Ideas", "at": "left of todo"}]));
        assert_eq!([order(&stage, "todo"), order(&stage, "done")], ["cab", "d"]);
        let x = |id: &str| stage.current().unwrap().thing(id).unwrap().pos.unwrap()[0];
        assert!(x("idea") < x("todo") && x("todo") < x("done"));
    }

    #[test]
    fn tasks_go_with_their_column_and_need_a_real_one() {
        let stage = after(&plan(), json!([{"op": "remove", "id": "todo"}]));
        assert_eq!(stage.current().unwrap().things.len(), 2);
        let error = plan().apply(&[json!({"op": "set", "id": "a", "column": "b"})]).unwrap_err();
        assert!(error.contains("must name a column"), "{error}");
    }

    #[test]
    fn tasks_never_overlap_and_stay_inside_their_column() {
        let long = "A task that somebody described with far too many words while thinking aloud about it";
        let stage = after(&plan(), json!([{"op": "set", "id": ["a", "b"], "title": long, "text": long, "who": "Sam"}]));
        let scene = Kanban.paint(stage.current().unwrap());
        let area = |id: &str| {
            let node = scene.nodes.iter().find(|n| n.key == id).unwrap();
            Rect::new(node.area.x + node.at[0], node.area.y + node.at[1], node.area.w, node.area.h)
        };
        assert!(area("a").bottom() < area("b").y && area("b").bottom() < area("c").y);
        assert!(area("c").bottom() < area("todo").bottom());
        assert_eq!(area("todo").h, area("done").h);
    }
}
