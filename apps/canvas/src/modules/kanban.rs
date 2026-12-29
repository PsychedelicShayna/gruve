//! A kanban board: tasks in columns, for plans that are carried out rather than drawn.
//!
//! A task's place is its column and its order there. Both are read from where it was last put, so a rough drag, "move 4 to
//! done" and "put 6 above 2" all end in the same tidy layout.

use serde_json::{Map, Value, json};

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
/// chats (tools): the room that the line about a copied task's source takes.
const SOURCE_HIGH: f32 = 26.0;

const KINDS: &[Kind] = &[
    Kind {
        name: "column",
        about: "a stage that tasks go through",
        fields: &[
            Field::new("title", Type::Text).required(),
            Field::new("color", Type::Color),
            Field::new("limit", Type::Count).about("how many tasks it should hold at most"),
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
            // chats (tools): set by `chat_copy`, and painted as one quiet line under the text.
            // Whose words it was copied from, and when. Only `chat_copy` writes it, so no guide names it.
            Field::new("source", Type::Text).unsaid(),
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

    fn tidies(&self) -> bool {
        false
    }

    /// The last word about a task counts: a column that is named later replaces a place beside another task.
    fn edited(&self, surface: &mut Surface, id: &str, given: &Map<String, Value>, _before: Option<&Thing>) {
        if given.contains_key("column")
            && !given.contains_key("at")
            && let Some(thing) = surface.things.iter_mut().find(|t| t.id == id)
        {
            thing.props.shift_remove("at");
        }
    }

    /// A task that was moved in the same batch must not go with the column it has left. A mistake about its new column has
    /// to be found now, because the task may be gone when everything is checked in the end.
    fn removing(&self, surface: &mut Surface, ids: &[String]) -> Result<(), String> {
        check_columns(surface)?;
        let leaves =
            |t: &&Thing| t.kind == "task" && t.props.contains_key("at") && ids.iter().any(|id| id == t.text("column"));
        let leaving: Vec<&Thing> = surface.things.iter().filter(leaves).collect();
        if leaving.is_empty() {
            return Ok(());
        }
        for task in leaving {
            let place = place_of(task);
            let names = place.iter().flat_map(|p| p.neighbours());
            if let Some(name) = names.into_iter().find(|name| surface.resolve(name).is_err()) {
                return Err(format!(
                    "task `{}` is placed beside `{name}`, which is not there yet, so its column is not known; add \
                     `{name}` first, or remove `{}` at the end",
                    task.id,
                    task.text("column")
                ));
            }
        }
        check_places(surface)?;
        // The others keep what they were given, because a mistake in it is only found in the end.
        follow_neighbours(surface, |task| ids.iter().any(|id| id == task.text("column")));
        Ok(())
    }

    fn settle(&self, surface: &mut Surface) -> Result<(), String> {
        check_columns(surface)?;
        check_places(surface)?;
        follow_neighbours(surface, |_| true);
        arrange(surface);
        surface.things.iter_mut().for_each(|t| drop(t.props.shift_remove("at")));
        Ok(())
    }

    fn shifted<'a>(&self, before: &Surface, now: &'a Surface, held: &[&str]) -> Vec<&'a str> {
        let columns = now.things.iter().filter(|t| t.kind == "column").map(|c| ("task", c.id.as_str()));
        let rows = columns.chain([("column", "")]);
        rows.flat_map(|(kind, column)| {
            stayed(&order_of_both(before, now, kind, column), &order_of_both(now, before, kind, column), held)
        })
        .collect()
    }

    fn paint(&self, surface: &Surface) -> Scene {
        let of_kind = |kind: &'static str| surface.things.iter().filter(move |t| t.kind == kind);
        let tasks: Vec<_> = of_kind("task").filter_map(|t| Some((t, t.pos?, measure(t)))).collect();
        // All columns are as tall as the fullest one.
        let bottom = tasks.iter().map(|(_, pos, size)| pos[1] + size.high / 2.0).fold(LEAST_HIGH - PAD, f32::max);
        let columns: Vec<_> = of_kind("column")
            .filter_map(|c| Some((c, Rect::new(c.pos?[0] - WIDTH / 2.0, 0.0, WIDTH, bottom + PAD))))
            .collect();
        let bounds = Rect::around(columns.iter().map(|(_, area)| *area)).unwrap_or_default();
        let mut nodes = Vec::new();
        for (column, area) in columns {
            let count = tasks.iter().filter(|(t, ..)| t.text("column") == column.id).count();
            nodes.push(paint_column(column, area, count));
        }
        let finished = |t: &Thing| surface.thing(t.text("column")).is_some_and(|c| c.text("done") == "yes");
        nodes.extend(tasks.into_iter().map(|(task, pos, size)| paint_task(task, pos, size, finished(task))));
        Scene { bounds, dots: false, nodes, space: None }
    }

    /// Dropping a task anywhere over a column, or below it, puts it there. A column goes to the slot it is dropped in,
    /// and its tasks come along, because they are placed by their column.
    fn gesture(&self, surface: &Surface, id: &str, gesture: Gesture) -> Vec<Value> {
        let Gesture::Move(to) = gesture else { return vec![] };
        match surface.thing(id).map(|t| t.kind.as_str()) {
            Some("task") => {
                let away = |c: &Thing| c.pos.map_or(f32::MAX, |p| (p[0] - to[0]).abs());
                let columns = surface.things.iter().filter(|t| t.kind == "column");
                let nearest = columns.min_by(|a, b| away(a).total_cmp(&away(b)));
                nearest
                    .map(|column| json!({"op": "set", "id": id, "column": column.id, "at": to}))
                    .into_iter()
                    .collect()
            }
            Some("column") => put_columns(surface, &[id], to[0]),
            _ => vec![],
        }
    }

    /// Several columns or tasks stay one run, in the order they had, and go where the one that is dragged is dropped.
    fn carry_all(&self, surface: &Surface, ids: &[&str], by: [f32; 2]) -> Vec<Value> {
        let Some(to) = ids.first().and_then(|id| self.anchor(surface, id)).map(|at| [at[0] + by[0], at[1] + by[1]])
        else {
            return vec![];
        };
        match surface.thing(ids[0]).map(|t| t.kind.as_str()) {
            Some("column") => put_columns(surface, ids, to[0]),
            Some("task") => put_tasks(surface, ids, to[0], by[1]),
            _ => vec![],
        }
    }

    /// A column is painted from its top left corner.
    fn anchor(&self, surface: &Surface, id: &str) -> Option<[f32; 2]> {
        let thing = surface.thing(id)?;
        let [x, y] = thing.pos?;
        Some(if thing.kind == "column" { [x - WIDTH / 2.0, 0.0] } else { [x, y] })
    }

    /// Tasks go with tasks and columns with columns: a task that moved as far as its column would leave it.
    fn together(&self, surface: &Surface, id: &str, other: &str) -> bool {
        surface.thing(id).map(|t| &t.kind) == surface.thing(other).map(|t| &t.kind)
    }

    fn handle(&self, _surface: &Surface, thing: &Thing) -> Option<&'static str> {
        (thing.kind == "column").then_some("move")
    }
}

/// `count` places in a row between two others, or beside the one that is there.
fn between(low: Option<f32>, high: Option<f32>, count: usize) -> impl Iterator<Item = f32> {
    let pitch = WIDTH + COLUMN_GAP;
    let (low, high) = match (low, high) {
        (Some(low), Some(high)) => (low, high),
        (Some(low), None) => (low, low + pitch),
        (None, high) => (high.unwrap_or(pitch) - pitch, high.unwrap_or(pitch)),
    };
    (1..=count).map(move |i| low + (high - low) * i as f32 / (count + 1) as f32)
}

/// The edits that put columns, the dragged one first, where its left edge is dropped at `x`: it takes the slot that is
/// nearest, so half a column of way is enough, and the others that go along stay beside it in their order.
fn put_columns(surface: &Surface, ids: &[&str], x: f32) -> Vec<Value> {
    let mut columns: Vec<(&Thing, f32)> =
        surface.things.iter().filter(|t| t.kind == "column").filter_map(|c| Some((c, c.pos?[0]))).collect();
    columns.sort_by(|a, b| a.1.total_cmp(&b.1));
    let (run, rest): (Vec<_>, Vec<_>) = columns.into_iter().partition(|(c, _)| ids.contains(&c.id.as_str()));
    let Some(dragged) = run.iter().position(|(c, _)| ids.first().is_some_and(|id| c.id == *id)) else { return vec![] };
    let slot = (x / (WIDTH + COLUMN_GAP)).round() as isize - dragged as isize;
    let first = slot.clamp(0, rest.len() as isize) as usize;
    let side = |i: Option<usize>| i.and_then(|i| rest.get(i)).map(|(_, x)| *x);
    let places = between(side(first.checked_sub(1)), side(Some(first)), run.len());
    run.iter().zip(places).map(|((c, _), x)| json!({"op": "set", "id": c.id, "at": [x, 0.0]})).collect()
}

/// The edits that put tasks into the column nearest to `x` as one run, in the order they had. They pass another task
/// when the first of them that reaches it, going `down` by this much, is beyond its middle.
fn put_tasks(surface: &Surface, ids: &[&str], x: f32, down: f32) -> Vec<Value> {
    let away = |c: &&Thing| c.pos.map_or(f32::MAX, |p| (p[0] - x).abs());
    let columns = surface.things.iter().filter(|t| t.kind == "column");
    let Some(column) = columns.min_by(|a, b| away(a).total_cmp(&away(b))) else { return vec![] };
    let tasks = || surface.things.iter().filter(|t| t.kind == "task").filter_map(|t| Some((t, t.pos?)));
    let mut run: Vec<_> = tasks().filter(|(t, _)| ids.contains(&t.id.as_str())).collect();
    run.sort_by(|(_, a), (_, b)| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let heights = run.iter().map(|(_, pos)| pos[1]);
    let front = down + if down < 0.0 { heights.fold(f32::MAX, f32::min) } else { heights.fold(f32::MIN, f32::max) };
    let mut rest: Vec<f32> = tasks()
        .filter(|(t, _)| t.text("column") == column.id && !ids.contains(&t.id.as_str()))
        .map(|(_, pos)| pos[1])
        .collect();
    rest.sort_by(f32::total_cmp);
    // Exactly on a middle is not beyond it, whichever way the run goes.
    let first = rest.iter().filter(|y| **y < front || (down < 0.0 && **y == front)).count();
    let places = between(first.checked_sub(1).map(|i| rest[i]), rest.get(first).copied(), run.len());
    let put = |(task, y): (&Thing, f32)| json!({"op": "set", "id": task.id, "column": column.id, "at": [x, y]});
    run.iter().map(|(task, _)| *task).zip(places).map(put).collect()
}

fn place_of(thing: &Thing) -> Option<Place> {
    thing.props.get("at").and_then(Place::parse)
}

/// The things a thing asked to be beside. They may be named by number.
fn neighbours<'a>(surface: &'a Surface, thing: &Thing) -> Vec<&'a Thing> {
    let names = place_of(thing).map(|place| place.neighbours().iter().map(ToString::to_string).collect::<Vec<_>>());
    names.into_iter().flatten().filter_map(|name| surface.thing(&surface.resolve(&name).ok()?)).collect()
}

/// The column of a task. "Above 2" also means the column of 2, whatever column the task had before, and 2 may have been
/// moved in the same way. `left` ends a chain that leads back to itself.
fn column_of(surface: &Surface, task: &Thing, left: usize) -> String {
    match neighbours(surface, task).first() {
        Some(neighbour) if neighbour.kind == "column" => neighbour.id.clone(),
        Some(neighbour) if left > 0 => column_of(surface, neighbour, left - 1),
        _ => task.text("column").to_owned(),
    }
}

fn follow_neighbours(surface: &mut Surface, which: impl Fn(&Thing) -> bool) {
    let moved = |t: &&Thing| t.kind == "task" && t.props.contains_key("at") && which(t);
    let count = surface.things.len();
    let columns: Vec<_> =
        surface.things.iter().filter(moved).map(|t| (t.id.clone(), column_of(surface, t, count))).collect();
    for (id, column) in columns {
        if let Some(task) = surface.things.iter_mut().find(|t| t.id == id) {
            task.props.insert("column".into(), json!(column));
        }
    }
}

/// Whether every task is in a column, as far as that is known.
fn check_columns(surface: &Surface) -> Result<(), String> {
    for task in surface.things.iter().filter(|t| t.kind == "task") {
        let column = task.text("column");
        if surface.thing(column).is_some_and(|c| c.kind != "column") {
            return Err(format!("`column` of task `{}` must name a column, not `{column}`", task.id));
        }
    }
    Ok(())
}

/// Refuses places that cannot all be true.
fn check_places(surface: &Surface) -> Result<(), String> {
    for thing in surface.things.iter().filter(|t| t.props.contains_key("at")) {
        let all = neighbours(surface, thing);
        if thing.kind == "column"
            && let Some(task) = all.iter().find(|t| t.kind != "column")
        {
            return Err(format!("column `{}` can only be beside a column, not beside task `{}`", thing.id, task.id));
        }
        if let [a, b] = all[..]
            && a.id == b.id
        {
            return Err(format!("`{}` cannot be between `{}` and itself", thing.id, a.id));
        }
        // Follow every chain of requests. One that comes back asks for the impossible.
        let (mut open, mut seen) = (all.clone(), Vec::new());
        while let Some(next) = open.pop() {
            if next.id == thing.id {
                let other = all.first().map_or("", |t| &t.id);
                return Err(format!(
                    "`{}` is placed beside `{other}`, which is itself placed by where `{}` is; place one of them by its \
                     column, or beside something else",
                    thing.id, thing.id
                ));
            }
            if !seen.contains(&&next.id) {
                seen.push(&next.id);
                open.extend(neighbours(surface, next));
            }
        }
        if let [a, b] = all[..]
            && thing.kind == "task"
        {
            if let Some(column) = all.iter().find(|t| t.kind != "task") {
                let (id, column) = (&thing.id, &column.id);
                return Err(format!("task `{id}` can be between two tasks, but `{column}` is a column"));
            }
            let [one, other] = [a, b].map(|t| column_of(surface, t, surface.things.len()));
            if one != other {
                let (id, a, b) = (&thing.id, &a.id, &b.id);
                return Err(format!("`{id}` cannot be between `{a}` and `{b}`, which are in different columns"));
            }
        }
    }
    Ok(())
}

/// The things of one kind that are in both states and in the same column, in the order they have in `of`.
fn order_of_both<'a>(of: &'a Surface, other: &Surface, kind: &str, column: &str) -> Vec<&'a str> {
    let here = |t: &Thing| t.kind == kind && t.text("column") == column;
    let mut both: Vec<&Thing> = of.things.iter().filter(|t| here(t) && other.thing(&t.id).is_some_and(here)).collect();
    let axis = usize::from(kind == "task");
    both.sort_by(|a, b| a.pos.unwrap_or_default()[axis].total_cmp(&b.pos.unwrap_or_default()[axis]));
    both.iter().map(|t| t.id.as_str()).collect()
}

/// The most things that can stay where they are when the rest is moved to get from one order to the other. What a person
/// `held` is what moved, if either it or something else could have been.
fn stayed<'a>(before: &[&str], now: &[&'a str], held: &[&str]) -> Vec<&'a str> {
    let places: Vec<_> = now.iter().map(|id| before.iter().position(|b| b == id)).collect();
    let weight = |i: usize| if held.contains(&now[i]) { 1 } else { now.len() + 1 };
    // For each thing, how much the best run that ends with it weighs, and what comes before it there.
    let mut runs: Vec<(usize, Option<usize>)> = Vec::new();
    for (i, place) in places.iter().enumerate() {
        let earlier = (0..i).filter(|j| places[*j] < *place).max_by_key(|j| runs[*j].0);
        runs.push((earlier.map_or(0, |j| runs[j].0) + weight(i), earlier));
    }
    let mut last = (0..runs.len()).max_by_key(|i| runs[*i].0);
    let mut stayed = Vec::new();
    while let Some(i) = last {
        stayed.push(now[i]);
        last = runs[i].1;
    }
    stayed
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
    // The things it should stand beside, and whether after the first of them.
    let beside = |t: &Thing| {
        let here = |id: &String| things.iter().any(|o| o.id == *id && o.id != t.id);
        match place_of(t) {
            Some(Place::Beside(id, direction)) if here(&id) => {
                Some((vec![id], direction[axis] > 0.0 || direction[1 - axis] > 0.0))
            }
            Some(Place::Between(a, b)) if here(&a) && here(&b) => Some((vec![a, b], true)),
            _ => None,
        }
    };
    let (asking, mut sorted): (Vec<&Thing>, Vec<&Thing>) = things.iter().partition(|t| beside(t).is_some());
    sorted.sort_by(|a, b| key(a).total_cmp(&key(b)));
    // One request may name a thing that is itself still to be placed.
    let mut asking = asking;
    while !asking.is_empty() {
        let placed = |id: &String| sorted.iter().position(|s| s.id == *id);
        let ready =
            asking.iter().position(|t| beside(t).is_some_and(|(ids, _)| ids.iter().all(|id| placed(id).is_some())));
        let thing = asking.remove(ready.unwrap_or(0));
        let place =
            beside(thing).and_then(|(ids, after)| Some(ids.iter().filter_map(placed).min()? + usize::from(after)));
        sorted.insert(place.unwrap_or(sorted.len()), thing);
    }
    sorted
}

struct Measured {
    title: Vec<String>,
    body: Vec<String>,
    /// The line with the person and the date, if there is one.
    foot: bool,
    /// chats (tools): whose words it was copied from, on one line. Empty for a task that was not copied.
    source: String,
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
    let source = text::clip(task.text("source"), SMALL, room);
    high += if source.is_empty() { 0.0 } else { SOURCE_HIGH };
    Measured { title, body, foot, source, high }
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
        traced: false,
        n: Some(column.n),
        at: [area.x, area.y],
        area: Rect::new(0.0, 0.0, area.w, area.h),
        drag: false,
        enter: Enter::Fade,
        shapes,
    }
}

fn paint_task(task: &Thing, at: [f32; 2], size: Measured, finished: bool) -> Node {
    let Measured { title, body, foot, source, high } = size;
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
        top += 4.0 + body.len() as f32 * TEXT.size * LEADING;
    }
    if !source.is_empty() {
        let ink = if finished { "ink/35" } else { "ink/50" };
        shapes.push(Shape::text([left, top + 6.0], vec![source], SMALL, LEADING, ink));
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
        traced: false,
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
    fn only_what_was_moved_is_told_as_moved() {
        let news = |edits: Value| crate::news::since(Some(&plan()), &after(&plan(), edits), &[]);
        let told = news(json!([{"op": "set", "id": "a", "at": "below c"}]));
        assert!(told.len() == 1 && told[0].starts_with("The person moved #3 `a`"), "{told:?}");
        // The column it left closes up and the one it comes to makes room.
        let told = news(json!([{"op": "set", "id": "a", "at": "above d"}]));
        assert!(told.len() == 1 && told[0].contains("changed on `s`: #3 a"), "{told:?}");
        let told = news(json!([{"op": "remove", "id": "a"}]));
        assert_eq!(told, ["The person removed #3 `a` from `s`."]);
        let told = news(json!([{"op": "set", "id": "todo", "at": "right of done"}]));
        assert!(told.len() == 1 && told[0].starts_with("The person moved #"), "{told:?}");
        let told = news(json!([{"op": "set", "id": "a", "text": "A long story. ".repeat(20)}]));
        assert!(told.len() == 1 && told[0].contains("changed"), "{told:?}");
    }

    #[test]
    fn of_two_tasks_that_changed_places_the_one_that_was_held_moved() {
        for (id, at) in [("a", "below b"), ("b", "above a"), ("b", "below c"), ("c", "above b")] {
            let now = after(&plan(), json!([{"op": "set", "id": id, "at": at}]));
            let told = crate::news::since(Some(&plan()), &now, &[("s".into(), id.into())]);
            assert!(told.len() == 1 && told[0].contains(&format!("`{id}`")), "{told:?}");
        }
    }

    #[test]
    fn a_task_is_never_between_columns() {
        for (id, between) in [("d", "todo and done"), ("d", "done and todo"), ("a", "b and done")] {
            let edit = json!({"op": "set", "id": id, "at": format!("between {between}")});
            let error = plan().apply(&[edit]).unwrap_err();
            assert!(error.contains("is a column"), "{error}");
        }
    }

    #[test]
    fn a_task_that_was_moved_away_survives_its_old_column() {
        for (a, d, todo) in [("a", "d", "todo"), ("#3", "#6", "#1")] {
            let edits = json!([{"op": "set", "id": a, "at": format!("above {d}")}, {"op": "remove", "id": todo}]);
            let stage = after(&plan(), edits);
            assert_eq!(order(&stage, "done"), "ad");
            assert_eq!(stage.current().unwrap().thing("a").unwrap().n, 3);
        }
        // Also if what it stands beside has only just been moved.
        let chain = json!([{"op": "set", "id": "b", "at": "above d"}, {"op": "set", "id": "a", "at": "above b"}]);
        assert_eq!([order(&after(&plan(), chain), "todo"), order(&plan(), "done")], ["c", "d"]);
        let chain = json!([{"op": "set", "id": "a", "at": "above b"}, {"op": "set", "id": "b", "at": "above d"}, {"op": "remove", "id": "todo"}]);
        assert_eq!(order(&after(&plan(), chain), "done"), "abd");
    }

    #[test]
    fn no_task_disappears_because_its_new_place_is_unclear() {
        let new = json!({"kind": "task", "id": "e", "column": "done", "title": "E"});
        let (to, remove) = (json!({"op": "set", "id": "a", "at": "above e"}), json!({"op": "remove", "id": "todo"}));
        let refused = |edits: Value| plan().apply(edits.as_array().unwrap()).unwrap_err();
        let error = refused(json!([to, remove, new]));
        assert!(error.starts_with("Edit 2 is wrong") && error.contains("add `e` first"), "{error}");
        for edits in [json!([to, new, remove]), json!([new, to, remove])] {
            assert_eq!(order(&after(&plan(), edits), "done"), "dae");
        }
        // A column can also be named by its number, and what is moved then stays just the same.
        for column in ["todo", "#1"] {
            let edit = |id: &str, at: &str| json!({"op": "set", "id": id, "column": column, "at": at});
            let stage = after(&plan(), json!([edit("a", "above d"), remove]));
            assert_eq!(order(&stage, "done"), "ad");
            assert!(refused(json!([edit("a", "above e"), remove, new])).contains("add `e` first"));
            assert!(refused(json!([edit("a", "above b"), edit("b", "above a"), remove])).contains("by its column"));
            assert!(refused(json!([edit("a", "between b and #4"), remove])).contains("and itself"));
        }
        for done in ["done", "#2"] {
            let edits = json!([
                {"op": "set", "id": "a", "at": "between b and d"}, {"op": "set", "id": "b", "column": done}, remove
            ]);
            assert_eq!(order(&after(&plan(), edits), "done"), "dab");
        }
        // The same edits are refused with and without the removal.
        let (a, b) =
            (json!({"op": "set", "id": "a", "at": "above b"}), json!({"op": "set", "id": "b", "at": "above a"}));
        for edits in [json!([a, b]), json!([a, b, remove])] {
            assert!(refused(edits).contains("place one of them by its column"));
        }
        let apart = json!({"op": "set", "id": "a", "at": "between b and d"});
        for edits in [json!([apart]), json!([apart, remove])] {
            assert!(refused(edits).contains("different columns"));
        }
        // Removing something else is no reason to refuse.
        let other = json!([to, {"op": "remove", "id": "c"}, new]);
        assert_eq!(order(&after(&plan(), other), "done"), "dae");
    }

    #[test]
    fn places_that_contradict_each_other_are_refused_or_the_last_one_counts() {
        let refused = |edits: Value| plan().apply(edits.as_array().unwrap()).unwrap_err();
        let error =
            refused(json!([{"op": "set", "id": "a", "at": "above b"}, {"op": "set", "id": "b", "at": "above a"}]));
        assert!(error.contains("place one of them by its column"), "{error}");
        assert!(refused(json!([{"op": "set", "id": "a", "at": "above a"}])).contains("beside"));
        assert!(
            refused(json!([{"op": "set", "id": "a", "at": "between b and #4"}])).contains("between `b` and itself")
        );
        assert!(refused(json!([{"op": "set", "id": "a", "at": "between b and d"}])).contains("different columns"));
        assert!(refused(json!([{"op": "set", "id": "todo", "at": "left of a"}])).contains("only be beside a column"));
        let back = json!([{"op": "set", "id": "a", "at": "above d"}, {"op": "set", "id": "a", "column": "todo"}]);
        assert_eq!(order(&after(&plan(), back), "done"), "d");
        for between in ["between a and b", "between b and a"] {
            assert_eq!(order(&after(&plan(), json!([{"op": "set", "id": "c", "at": between}])), "todo"), "acb");
        }
    }

    #[test]
    fn a_limit_is_a_number_of_tasks() {
        for limit in [json!(-1), json!(0.5), json!(1e-80), json!(5000)] {
            let error = plan().apply(&[json!({"op": "set", "id": "todo", "limit": limit})]).unwrap_err();
            assert!(error.contains("a whole number from 0 to 999"), "{error}");
        }
        assert!(plan().apply(&[json!({"op": "set", "id": "todo", "limit": 2})]).is_ok());
        assert!(plan().apply(&[json!({"op": "tidy"})]).unwrap_err().contains("nothing to arrange"));
    }

    #[test]
    fn a_wrong_column_is_noticed_before_anything_is_removed() {
        let stage = stage(json!([
            {"op": "open", "surface": "s", "module": "kanban"},
            {"kind": "column", "id": "2", "title": "To do"},
            {"kind": "column", "id": "1", "title": "Done"},
            {"kind": "task", "id": "a", "column": "2", "title": "a"},
            {"kind": "task", "id": "b", "column": "2", "title": "b"},
            {"kind": "task", "id": "d", "column": "1", "title": "d"},
        ]));
        let wrong = json!({"op": "set", "id": "a", "column": "#4", "at": "above #5"});
        for gone in ["#1", "b"] {
            let error = stage.apply(&[wrong.clone(), json!({"op": "remove", "id": gone})]).unwrap_err();
            assert!(error.contains("`column` of task `a` must name a column, not `b`"), "{error}");
        }
    }

    #[test]
    fn a_column_that_is_not_there_is_noticed_although_another_task_is_moved_out_of_the_way() {
        let edit = |id: &str, column: &str, at: &str| json!({"op": "set", "id": id, "column": column, "at": at});
        let beside = json!({"op": "set", "id": "b", "at": "above c"});
        let remove = json!({"op": "remove", "id": "todo"});
        for column in ["typo", "#99"] {
            let edits = [edit("d", column, "above b"), beside.clone(), remove.clone()];
            let error = plan().apply(&edits).unwrap_err();
            assert!(error.contains(column.trim_start_matches('#')), "{error}");
        }
        // One that comes later in the list is there in the end.
        let later = json!({"kind": "column", "id": "later", "title": "Later"});
        let stage = after(&plan(), json!([{"op": "set", "id": "d", "column": "later"}, beside, remove, later]));
        assert_eq!([order(&stage, "later"), order(&stage, "done")], ["d", ""]);
    }

    #[test]
    fn a_rough_drop_finds_the_column_and_the_order() {
        let stage = plan();
        let surface = stage.current().unwrap();
        let [x, y] = surface.thing("d").unwrap().pos.unwrap();
        let drop = |to| after(&stage, Value::Array(Kanban.gesture(surface, "b", Gesture::Move(to))));
        assert_eq!(order(&drop([x + 90.0, y - 20.0]), "done"), "bd");
        assert_eq!(order(&drop([x + 900.0, y + 5000.0]), "done"), "db");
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
    fn a_copied_task_says_whose_words_it_was_on_a_line_of_its_own() {
        let texts = |stage: &Stage| {
            let scene = Kanban.paint(stage.current().unwrap());
            let node = scene.nodes.iter().find(|n| n.key == "a").unwrap();
            (serde_json::to_string(&node.shapes).unwrap(), node.area.h)
        };
        let (plain, low) = texts(&plan());
        let source = "Sam in team, Tue 09:14";
        let copied = after(&plan(), json!([{"op": "set", "id": "a", "text": "Before Friday", "source": source}]));
        let (shapes, high) = texts(&copied);
        assert!(shapes.contains(source) && !plain.contains(source), "{shapes}");
        let with_text = after(&plan(), json!([{"op": "set", "id": "a", "text": "Before Friday"}]));
        assert_eq!(high, texts(&with_text).1 + SOURCE_HIGH);
        assert!(high > low);
        // The line is below the text and never wider than the task.
        let long = after(&plan(), json!([{"op": "set", "id": "a", "source": source.repeat(9)}]));
        assert!(texts(&long).0.contains('…'));
        // The assistant reads it with the task.
        assert!(copied.current().unwrap().describe().contains("source:\"Sam in team, Tue 09:14\""));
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

    /// The columns from left to right.
    fn columns(stage: &Stage) -> String {
        let surface = stage.current().unwrap();
        let mut columns: Vec<_> = surface.things.iter().filter(|t| t.kind == "column").collect();
        columns.sort_by(|a, b| a.pos.unwrap()[0].total_cmp(&b.pos.unwrap()[0]));
        columns.iter().map(|c| c.id.as_str()).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_column_goes_to_the_slot_it_is_dropped_in_and_its_tasks_come_along() {
        let stage = plan();
        let surface = stage.current().unwrap();
        let (before, tasks) = (columns(&stage), [order(&stage, "todo"), order(&stage, "done")]);
        let names: Vec<&str> = before.split(' ').collect();
        let (first, last) = (names[0], names[names.len() - 1]);
        let corner = |id: &str| Kanban.anchor(surface, id).unwrap();
        assert_eq!(Kanban.handle(surface, surface.thing(first).unwrap()), Some("move"));
        assert_eq!(Kanban.handle(surface, surface.thing("a").unwrap()), None);
        // Dropped a little to the right of the last column, the first one is the last.
        let edits = Kanban.gesture(surface, first, Gesture::Move([corner(last)[0] + 40.0, 90.0]));
        let moved = after(&stage, json!(edits));
        let now = columns(&moved);
        assert!(now.ends_with(first) && now.starts_with(last), "{now}");
        assert_ne!(now, before);
        assert_eq!([order(&moved, "todo"), order(&moved, "done")], tasks);
        // Half a column of way is enough, in both directions, and less than that changes nothing.
        let pitch = WIDTH + COLUMN_GAP;
        let drop = |id: &str, by: f32| {
            let edits = Kanban.gesture(surface, id, Gesture::Move([corner(id)[0] + by, 0.0]));
            columns(&after(&stage, json!(edits)))
        };
        let swapped = format!("{last} {first}");
        assert_eq!(
            [drop(first, pitch), drop(first, pitch * 0.6), drop(last, -pitch), drop(last, -pitch * 0.6)],
            [swapped.clone(), swapped.clone(), swapped.clone(), swapped]
        );
        assert_eq!([drop(first, pitch * 0.4), drop(last, -pitch * 0.4)], [before.clone(), before.clone()]);
        // Let go where it was, nothing changes.
        let edits = Kanban.gesture(surface, first, Gesture::Move(corner(first)));
        assert_eq!(columns(&after(&stage, json!(edits))), before);
        assert!(Kanban.gesture(surface, first, Gesture::Resize([10.0, 10.0])).is_empty());
    }

    #[test]
    fn several_that_are_carried_stay_one_run_among_the_others() {
        let stage = after(&plan(), json!([{"kind": "task", "id": "e", "column": "todo", "title": "E"}]));
        let surface = stage.current().unwrap();
        let y = |id: &str| surface.thing(id).unwrap().pos.unwrap()[1];
        let row = y("b") - y("a");
        let carried = |ids: &[&str], by: [f32; 2]| after(&stage, json!(Kanban.carry_all(surface, ids, by)));
        // a and b dragged to just below c: not one of them on each side of e.
        assert_eq!(order(&carried(&["a", "b"], [0.0, row * 1.2]), "todo"), "cabe");
        assert_eq!(order(&carried(&["b", "a"], [0.0, row * 1.2]), "todo"), "cabe");
        // c and e, which are not neighbours, dragged to the top by the lower one.
        assert_eq!(order(&carried(&["e", "c"], [0.0, -row * 3.5]), "todo"), "ceab");
        // Exactly on the middle of the next task is not past it, going down or going up.
        assert_eq!(order(&carried(&["a", "b"], [0.0, y("c") - y("b")]), "todo"), "abce");
        assert_eq!(order(&carried(&["c", "e"], [0.0, y("b") - y("c")]), "todo"), "abce");
        // Into another column, above and below what is there.
        let across = surface.thing("done").unwrap().pos.unwrap()[0] - surface.thing("todo").unwrap().pos.unwrap()[0];
        let over = carried(&["b", "c"], [across, -row * 2.0]);
        assert_eq!([order(&over, "todo"), order(&over, "done")], ["ae", "bcd"]);
        assert_eq!(order(&carried(&["b", "c"], [across, row * 4.0]), "done"), "dbc");
        // Columns: two neighbours go past a third together.
        let stage = after(&stage, json!([{"kind": "column", "id": "later", "title": "Later"}]));
        let surface = stage.current().unwrap();
        let pitch = WIDTH + COLUMN_GAP;
        let carried = |ids: &[&str], by: f32| columns(&after(&stage, json!(Kanban.carry_all(surface, ids, [by, 0.0]))));
        assert_eq!(columns(&stage), "todo done later");
        assert_eq!(carried(&["todo", "done"], pitch * 0.6), "later todo done");
        assert_eq!(carried(&["done", "todo"], pitch * 0.6), "later todo done");
        assert_eq!(carried(&["todo", "done"], pitch * 0.4), "todo done later");
        // Two that were apart come together where the dragged one is dropped.
        assert_eq!(carried(&["later", "todo"], -pitch), "todo later done");
    }
}
