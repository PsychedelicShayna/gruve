//! Pictures of chosen things: a card, a column with its tasks, a few things and the links between them.
//!
//! The server says what belongs in the picture, because only it knows which things hold others. A window paints it,
//! because only a window has a painter, a clipboard and a place for downloads. So a picture is ordered here and made
//! there: `Exports::order` names the things and tells one window, which answers with `exported`. An order is for one
//! window and for the canvas exactly as that window was last told of it, so that a late one cannot become a picture of
//! another canvas.

use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::oneshot;

use super::live::Page;
use super::tools::{Finish, Host, Reply, Run, ToolSpec};
use crate::hub::Hub;
use crate::permissions::Operation;
use crate::schema::Type;
use crate::stage::{Stage, Surface, Thing};

pub const EXPORT: &str = "canvas_export";

/// How long a window may take to paint. Fonts and pictures are there already, so this is long.
const PATIENCE: Duration = Duration::from_secs(20);

/// Where a picture goes.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum To {
    File,
    Clipboard,
    /// Nowhere yet: the window shows the picture in its frame view first, where the person saves or copies it. Only a
    /// window asks for this.
    Frame,
}

impl To {
    /// From what the assistant wrote. Only the very word means the clipboard.
    fn asked(arguments: &Value) -> Self {
        if arguments["to"] == "clipboard" { To::Clipboard } else { To::File }
    }

    fn name(self) -> &'static str {
        match self {
            To::File => "file",
            To::Clipboard => "clipboard",
            To::Frame => "frame",
        }
    }

    /// As the question to the person names it.
    fn place(self) -> &'static str {
        match self {
            To::File => "a file in the downloads",
            To::Clipboard => "the clipboard",
            To::Frame => "the frame view",
        }
    }
}

/// The proportions and margins a framed picture can have, as the window knows them.
const PROPORTIONS: [&str; 5] = ["as-is", "16:9", "4:3", "1:1", "3:4"];
const MARGINS: [&str; 3] = ["tight", "balanced", "roomy"];

/// The frame that the assistant asked for, if it named a proportion or a margin: what the window is told with the
/// order. A word that is none of the choices is a mistake, not a picture in some other shape.
fn framing(arguments: &Value) -> Result<Option<Value>, String> {
    let mut frame = serde_json::Map::new();
    for (name, choices) in [("proportion", &PROPORTIONS[..]), ("margin", &MARGINS[..])] {
        match &arguments[name] {
            Value::Null => {}
            Value::String(word) if choices.contains(&word.as_str()) => drop(frame.insert(name.into(), json!(word))),
            other => return Err(format!("`{name}` must be one of {}, not {other}.", choices.join(", "))),
        }
    }
    Ok((!frame.is_empty()).then_some(Value::Object(frame)))
}

/// A picture that the assistant asked for holds nothing of a chat, by the test its own pictures use: what others wrote
/// there is not its to hand on. A picture that the person frames or exports with their own hand may show it.
fn withheld(assistant: bool, on: &Surface) -> Result<(), String> {
    if assistant && super::eyes::chat(on) {
        return Err(format!(
            "`{}` is a {}. Nothing was exported: the person can export it themselves.",
            on.id,
            super::eyes::CHAT
        ));
    }
    Ok(())
}

/// The things a thing cannot be without: what its `Ref` and `End` fields name.
fn anchors<'a>(surface: &Surface, thing: &'a Thing) -> Vec<&'a str> {
    let kinds = surface.module().kinds();
    let Some(kind) = kinds.iter().find(|kind| kind.name == thing.kind) else { return vec![] };
    let fields = kind.fields.iter().filter(|field| matches!(field.kind, Type::Ref | Type::End));
    fields.map(|field| thing.text(field.name)).filter(|id| !id.is_empty()).collect()
}

/// The things a thing holds: what its `Refs` fields name.
fn members<'a>(surface: &Surface, thing: &'a Thing) -> Vec<&'a str> {
    let kinds = surface.module().kinds();
    let Some(kind) = kinds.iter().find(|kind| kind.name == thing.kind) else { return vec![] };
    let fields = kind.fields.iter().filter(|field| matches!(field.kind, Type::Refs));
    fields.flat_map(|field| thing.list(field.name)).collect()
}

/// Everything that comes along with these things, in the order of the surface. A thing brings what it holds, such as
/// the members of a group. And a thing comes along when everything it hangs on is there: a task with its column, a
/// link when both of its ends are in the picture. That follows from the fields alone, so it holds for every module.
pub fn expand(surface: &Surface, ids: &[String]) -> Vec<String> {
    let mut chosen: Vec<&str> = ids.iter().map(String::as_str).filter(|id| surface.thing(id).is_some()).collect();
    loop {
        let before = chosen.len();
        for thing in &surface.things {
            if chosen.contains(&thing.id.as_str()) {
                for member in members(surface, thing) {
                    if surface.thing(member).is_some() && !chosen.contains(&member) {
                        chosen.push(member);
                    }
                }
            } else {
                let needs = anchors(surface, thing);
                if !needs.is_empty() && needs.iter().all(|id| chosen.contains(id)) {
                    chosen.push(&thing.id);
                }
            }
        }
        if chosen.len() == before {
            break;
        }
    }
    surface.things.iter().filter(|thing| chosen.contains(&thing.id.as_str())).map(|thing| thing.id.clone()).collect()
}

/// The surface that is meant and the ids of the things on it, from ids or call numbers. Numbers belong to a surface, so
/// without one it is the first surface in view that has them all. A window only has what it shows, so a surface that
/// is not in view is refused.
pub fn resolve(stage: &Stage, surface: Option<&str>, things: &[String]) -> Result<(String, Vec<String>), String> {
    if things.is_empty() {
        return Err("Name the things for the picture, by id or as #number.".into());
    }
    let all = |on: &Surface| things.iter().map(|name| on.resolve(name)).collect::<Result<Vec<_>, _>>();
    match surface {
        Some(id) => {
            let Some(on) = stage.in_view().find(|s| s.id == id) else {
                return Err(format!("surface `{id}` is not in view; show it first"));
            };
            Ok((on.id.clone(), all(on)?))
        }
        None => {
            let mut problem = "There is no surface in view.".to_owned();
            for on in stage.in_view() {
                match all(on) {
                    Ok(ids) => return Ok((on.id.clone(), ids)),
                    Err(why) if problem.ends_with("view.") => problem = why,
                    Err(_) => {}
                }
            }
            Err(problem)
        }
    }
}

const OTHER_CANVAS: &str = "The person opened another canvas since this was asked for. Nothing was exported.";

/// The canvas that a picture was asked of, as far as whoever asked can say. What is left out is not checked.
#[derive(Clone, Copy, Default)]
pub struct Meant<'a> {
    /// The document, as a window names it.
    pub doc: Option<&'a str>,
    /// The opening of a document, from `Hub::turn`.
    pub turn: Option<u64>,
}

/// A picture that a window was asked for and has not answered yet.
struct Open {
    id: u64,
    page: Page,
    doc: String,
    rev: u64,
    answer: oneshot::Sender<Result<String, String>>,
}

#[derive(Default)]
struct State {
    orders: u64,
    /// The windows that were used, the one that was used last at the end.
    used: Vec<Page>,
    open: Vec<Open>,
}

/// The pictures that windows are making.
#[derive(Default)]
pub struct Exports(Mutex<State>);

impl Exports {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The person used this window, so it makes the pictures that the assistant asks for.
    pub fn uses(&self, page: &Page) {
        let mut state = self.state();
        state.used.retain(|other| !other.is_gone() && !other.is(page));
        state.used.push(page.clone());
    }

    /// Asks a window for a picture of these things and of what comes along with them: `page`, or else the window that
    /// was used last and is still there. `meant` is the canvas that was asked about: if another one is open by now,
    /// nothing is ordered. What comes back is what the window says of it, or what went wrong.
    pub fn order(
        &self,
        hub: &Hub,
        surface: Option<&str>,
        things: &[String],
        to: To,
        page: Option<&Page>,
        meant: Meant,
    ) -> Result<oneshot::Receiver<Result<String, String>>, String> {
        self.order_framed(hub, surface, things, (to, None), page, meant)
    }

    /// Like `order`, with the frame of the picture beside where it goes: the proportion and the margin that were asked
    /// for, which the window turns into a size and a crop the way its frame view does.
    pub fn order_framed(
        &self,
        hub: &Hub,
        surface: Option<&str>,
        things: &[String],
        (to, frame): (To, Option<Value>),
        page: Option<&Page>,
        meant: Meant,
    ) -> Result<oneshot::Receiver<Result<String, String>>, String> {
        // The canvas as the windows were last told of it, with the number of that telling.
        let (stage, doc, rev, turn) = loop {
            let (before, stage) = ((hub.doc(), hub.turn()), hub.picture());
            if (hub.doc(), hub.turn()) == before {
                break (stage, before.0.0, before.0.1, before.1);
            }
        };
        // The numbers and ids were about another canvas, and this one may have things of the same name.
        if meant.turn.is_some_and(|said| said != turn) || meant.doc.is_some_and(|said| said != doc) {
            return Err(OTHER_CANVAS.into());
        }
        let (surface, things) = resolve(&stage, surface, things)?;
        let on = stage.surface(&surface).ok_or("That surface is gone.")?;
        // No window asked, so the assistant did: a chat is left out of its pictures, framed or not.
        withheld(page.is_none(), on)?;
        let keys = expand(on, &things);
        let mut state = self.state();
        let last = state.used.iter().rev().find(|page| !page.is_gone());
        let page = page.or(last).filter(|page| !page.is_gone()).cloned();
        let page = page.ok_or("There is no window that could make the picture. Nothing was exported.")?;
        // Whoever asked and went away waits for nothing.
        state.open.retain(|open| !open.answer.is_closed());
        state.orders += 1;
        let (answer, answered) = oneshot::channel();
        let id = state.orders;
        let mut order = json!({
            "type": "export", "id": id, "doc": doc, "rev": rev,
            "surface": surface, "things": things, "keys": keys, "to": to.name(),
        });
        if let Some(frame) = frame {
            order["frame"] = frame;
        }
        page.tell(&order);
        state.open.push(Open { id, page, doc, rev, answer });
        Ok(answered)
    }

    /// A window says what came of an order. Only the window that was asked can say so, and only about the canvas as it
    /// was ordered: anything else is not that picture.
    pub fn done(&self, page: &Page, id: u64, doc: Option<&str>, rev: u64, result: Result<String, String>) {
        let mut state = self.state();
        let Some(at) = state.open.iter().position(|open| open.id == id && open.page.is(page)) else { return };
        let open = state.open.remove(at);
        let same = doc == Some(&open.doc) && rev == open.rev;
        let _ = open.answer.send(if same {
            result
        } else {
            Err("The canvas changed before the picture was made. Nothing was exported; ask again.".into())
        });
    }
}

/// Lets the assistant ask for a picture by number. The picture goes to the person, not to the assistant.
pub fn tool() -> ToolSpec {
    ToolSpec {
        name: EXPORT,
        description: "Give the person a picture (PNG) of some things on a surface in view: as a file in their downloads, or on their clipboard. A column brings its tasks, a group its members, and a link comes along when both of its ends are in the picture. With `proportion` or `margin` the picture is framed: it only grows around the things, which stay whole and in the middle. You do not get the picture yourself.",
        parameters: json!({
            "type": "object",
            "properties": {
                "surface": {"type": "string", "description": "The surface the things are on. Left out: the first one in view that has them all"},
                "things": {"type": "array", "items": {"type": "string"}, "description": "Ids or #numbers of the things, such as [\"#3\", \"form\"]"},
                "to": {"type": "string", "enum": ["file", "clipboard"], "description": "Where the picture goes. `file` if left out"},
                "proportion": {"type": "string", "enum": PROPORTIONS, "description": "Width to height of the picture, on a flat surface. `as-is` if left out: as the things are"},
                "margin": {"type": "string", "enum": MARGINS, "description": "How much room is around the things in a framed picture. `balanced` if left out"},
            },
            "required": ["things"],
        }),
        needs: |arguments| (Operation::Export, To::asked(arguments).place().to_owned()),
        run: Run::Host(run),
    }
}

fn run(host: &Host, arguments: Value, finish: Finish) {
    let names = |value: &Value| value.as_str().map(str::to_owned).or_else(|| value.as_u64().map(|n| format!("#{n}")));
    // One thing that is no name makes the whole list wrong: a picture of the rest would not be what was asked for.
    let things: Option<Vec<String>> = arguments["things"].as_array().into_iter().flatten().map(names).collect();
    if finish.cancelled() {
        return;
    }
    let Some(things) = things else {
        return finish.done(Err("Every one of `things` must be an id or a #number.".into()));
    };
    // The words were said to one canvas. A yes that comes after another one was opened is not about that one.
    let meant = Meant { doc: None, turn: finish.turn() };
    let (surface, to) = (arguments["surface"].as_str(), To::asked(&arguments));
    let frame = match framing(&arguments) {
        Ok(frame) => frame,
        Err(problem) => return finish.done(Err(problem)),
    };
    let ordered = host.hub.exports.order_framed(&host.hub, surface, &things, (to, frame), None, meant);
    match ordered {
        Err(problem) => finish.done(Err(problem)),
        Ok(answered) => drop(tokio::spawn(async move {
            let result = match tokio::time::timeout(PATIENCE, answered).await {
                Ok(Ok(result)) => result,
                Ok(Err(_)) => Err("The window went away before the picture was made.".into()),
                Err(_) => Err("The window did not make the picture in time. Nothing is known of it.".into()),
            };
            finish.done(result.map(Reply::from));
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stage::tests::stage;

    fn ids(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    fn board() -> Stage {
        stage(json!([
            {"op": "open", "surface": "s", "module": "board", "title": "Sign-up"},
            {"kind": "card", "id": "form", "title": "Form"},
            {"kind": "card", "id": "confirm", "title": "Confirm"},
            {"kind": "card", "id": "done", "title": "Done"},
            {"kind": "link", "id": "l1", "from": "form", "to": "confirm"},
            {"kind": "link", "id": "l2", "from": "confirm", "to": "done"},
            {"kind": "group", "id": "g", "title": "Steps", "of": ["confirm", "done"]},
        ]))
    }

    fn kanban() -> Stage {
        stage(json!([
            {"op": "open", "surface": "k", "module": "kanban", "title": "Budget"},
            {"kind": "column", "id": "todo", "title": "To do"},
            {"kind": "column", "id": "doing", "title": "Doing"},
            {"kind": "task", "id": "a", "title": "Count", "column": "todo"},
            {"kind": "task", "id": "b", "title": "Check", "column": "todo"},
            {"kind": "task", "id": "c", "title": "Pay", "column": "doing"},
        ]))
    }

    #[test]
    fn a_thing_brings_what_it_holds_and_what_hangs_on_it_alone() {
        let (board, kanban) = (board(), kanban());
        let (board, kanban) = (board.surface("s").unwrap(), kanban.surface("k").unwrap());
        // A column brings its tasks, and not those of the column beside it.
        assert_eq!(expand(kanban, &ids(&["todo"])), ["todo", "a", "b"]);
        // A task alone does not bring its column.
        assert_eq!(expand(kanban, &ids(&["c"])), ["c"]);
        // A link comes only when both of its ends are in the picture.
        assert_eq!(expand(board, &ids(&["form"])), ["form"]);
        assert_eq!(expand(board, &ids(&["confirm", "form"])), ["form", "confirm", "l1"]);
        // A group brings its members, and they bring the link between them.
        assert_eq!(expand(board, &ids(&["g"])), ["confirm", "done", "l2", "g"]);
        // Each thing once, and nothing that is not there.
        assert_eq!(expand(board, &ids(&["form", "form", "nothing"])), ["form"]);
    }

    #[test]
    fn numbers_mean_the_first_surface_in_view_that_has_them_all() {
        let stage = stage(json!([
            {"op": "open", "surface": "s", "module": "board"},
            {"kind": "card", "id": "form", "title": "Form"},
            {"op": "open", "surface": "k", "module": "kanban"},
            {"kind": "column", "id": "todo", "title": "To do"},
            {"kind": "column", "id": "doing", "title": "Doing"},
            {"op": "show", "surfaces": ["s", "k"]},
        ]));
        assert_eq!(resolve(&stage, None, &ids(&["#1"])), Ok(("s".into(), ids(&["form"]))));
        assert_eq!(resolve(&stage, None, &ids(&["#1", "#2"])), Ok(("k".into(), ids(&["todo", "doing"]))));
        assert_eq!(resolve(&stage, Some("k"), &ids(&["#1"])), Ok(("k".into(), ids(&["todo"]))));
        assert_eq!(resolve(&stage, None, &ids(&["#9"])), Err("there is no `#9` on surface `s`".into()));
        assert!(resolve(&stage, None, &[]).is_err());
        // A window has only what it shows.
        let hidden = self::stage(json!([
            {"op": "open", "surface": "s", "module": "board"},
            {"kind": "card", "id": "form", "title": "Form"},
            {"op": "open", "surface": "k", "module": "kanban"},
        ]));
        assert_eq!(
            resolve(&hidden, Some("s"), &ids(&["form"])),
            Err("surface `s` is not in view; show it first".into())
        );
        assert_eq!(resolve(&hidden, None, &ids(&["form"])), Err("there is no `form` on surface `k`".into()));
    }

    #[test]
    fn a_frame_is_a_proportion_or_a_margin_of_the_few_that_there_are() {
        assert_eq!(framing(&json!({"things": ["#1"]})), Ok(None));
        assert_eq!(framing(&json!({"proportion": "16:9"})), Ok(Some(json!({"proportion": "16:9"}))));
        assert_eq!(
            framing(&json!({"proportion": "as-is", "margin": "roomy"})),
            Ok(Some(json!({"proportion": "as-is", "margin": "roomy"})))
        );
        // Another shape is not turned into one of these, and neither is a number.
        assert!(framing(&json!({"proportion": "21:9"})).unwrap_err().contains("16:9, 4:3"));
        assert!(framing(&json!({"margin": 12})).unwrap_err().starts_with("`margin` must be one of tight"));
        // Only a window asks for the frame view, and the assistant cannot: any other word is a file.
        assert_eq!(serde_json::from_value::<To>(json!("frame")).unwrap(), To::Frame);
        assert_eq!(To::asked(&json!({"to": "frame"})), To::File);
    }

    #[tokio::test]
    async fn an_order_carries_the_frame_only_when_one_was_asked_for() {
        let hub = hub_with(cards());
        let (exports, (page, mut own)) = (Exports::default(), Page::new());
        let frame = json!({"proportion": "1:1", "margin": "tight"});
        let how = (To::File, Some(frame.clone()));
        drop(exports.order_framed(&hub, None, &ids(&["#1"]), how, Some(&page), Meant::default()).unwrap());
        let asked = told(&mut own).unwrap();
        assert_eq!((&asked["frame"], &asked["keys"], &asked["to"]), (&frame, &json!(["form"]), &json!("file")));
        // The frame view is ordered like a picture, with what comes along, and says nothing of a frame itself.
        drop(
            exports
                .order(&hub, Some("s"), &ids(&["form", "confirm"]), To::Frame, Some(&page), Meant::default())
                .unwrap(),
        );
        let asked = told(&mut own).unwrap();
        assert_eq!((&asked["to"], &asked["keys"]), (&json!("frame"), &json!(["form", "confirm", "l1"])));
        assert!(asked.get("frame").is_none());
    }

    #[test]
    fn a_chat_is_left_out_of_a_picture_that_the_assistant_asked_for() {
        let stage = stage(json!([
            {"op": "open", "surface": "team", "module": "chat", "title": "Team"},
            {"kind": "feed", "id": "feed", "source": "team"},
            {"op": "open", "surface": "s", "module": "board", "title": "Sign-up"},
            {"kind": "card", "id": "form", "title": "Form"},
        ]));
        let (team, board) = (stage.surface("team").unwrap(), stage.surface("s").unwrap());
        let refused = withheld(true, team).unwrap_err();
        assert!(refused.starts_with("`team` is a chat, not shown to the assistant."), "{refused}");
        // The person's own hand may frame or export it, and any other surface is the assistant's to export.
        assert_eq!((withheld(false, team), withheld(true, board)), (Ok(()), Ok(())));
    }

    fn hub_with(edits: Value) -> Hub {
        let hub = Hub::open(None).unwrap();
        hub.edit(edits.as_array().unwrap()).unwrap();
        hub
    }

    fn told(own: &mut tokio::sync::mpsc::Receiver<std::sync::Arc<str>>) -> Option<Value> {
        own.try_recv().ok().map(|text| serde_json::from_str(&text).unwrap())
    }

    fn cards() -> Value {
        json!([
            {"op": "open", "surface": "s", "module": "board", "title": "Sign-up"},
            {"kind": "card", "id": "form", "title": "Form"},
            {"kind": "card", "id": "confirm", "title": "Confirm"},
            {"kind": "link", "id": "l1", "from": "form", "to": "confirm"},
        ])
    }

    #[tokio::test]
    async fn one_window_is_asked_for_the_picture_and_only_its_answer_about_that_canvas_counts() {
        let hub = hub_with(cards());
        let (exports, (first, mut first_own), (last, mut last_own)) = (Exports::default(), Page::new(), Page::new());
        let order =
            |page: Option<&Page>| exports.order(&hub, None, &ids(&["#1", "#2"]), To::Clipboard, page, Meant::default());
        // Without a window nobody can paint.
        assert!(order(None).unwrap_err().starts_with("There is no window"));
        exports.uses(&first);
        exports.uses(&last);

        // The window that was used last is asked, and no other, so that two windows do not save twice.
        let answered = order(None).unwrap();
        let (doc, rev) = hub.doc();
        let asked = told(&mut last_own).unwrap();
        assert_eq!(
            asked,
            json!({"type": "export", "id": 1, "doc": doc, "rev": rev, "surface": "s",
                "things": ["form", "confirm"], "keys": ["form", "confirm", "l1"], "to": "clipboard"})
        );
        assert_eq!(told(&mut first_own), None);
        // Another window cannot answer for it.
        exports.done(&first, 1, Some(&doc), rev, Ok("Not mine.".into()));
        exports.done(&last, 1, Some(&doc), rev, Ok("Copied.".into()));
        assert_eq!(answered.await, Ok(Ok("Copied.".into())));
        // An answer comes once.
        exports.done(&last, 1, Some(&doc), rev, Ok("Again.".into()));

        // A window that names itself is the one that is asked.
        let answered = order(Some(&first)).unwrap();
        assert_eq!(told(&mut first_own).unwrap()["id"], 2);
        assert_eq!(told(&mut last_own), None);
        // A picture of the canvas as it was before or after the order, or of another canvas, is not that picture.
        exports.done(&first, 2, Some(&doc), rev + 1, Ok("Saved.".into()));
        assert!(answered.await.unwrap().unwrap_err().starts_with("The canvas changed"));
        let answered = order(Some(&first)).unwrap();
        exports.done(&first, 3, Some("another"), rev, Ok("Saved.".into()));
        assert!(answered.await.unwrap().unwrap_err().starts_with("The canvas changed"));
        let answered = order(Some(&first)).unwrap();
        exports.done(&first, 4, None, rev, Ok("Saved.".into()));
        assert!(answered.await.unwrap().unwrap_err().starts_with("The canvas changed"));

        // What is not there is refused before any window hears of it.
        assert!(exports.order(&hub, None, &ids(&["#9"]), To::File, None, Meant::default()).is_err());
        assert!(exports.order(&hub, Some("x"), &ids(&["#1"]), To::File, None, Meant::default()).is_err());
        assert_eq!((told(&mut first_own).map(|m| m["id"].clone()), told(&mut last_own)), (Some(json!(3)), None));
        assert_eq!(told(&mut first_own).map(|m| m["id"].clone()), Some(json!(4)));
        assert_eq!(told(&mut first_own), None);

        // A window that is gone is not asked. The one that was used before it and is still there is.
        let (gone, own) = Page::new();
        exports.uses(&gone);
        drop(own);
        drop(order(None).unwrap());
        assert_eq!(told(&mut last_own).map(|m| m["id"].clone()), Some(json!(5)));
        assert_eq!(told(&mut first_own), None);
        // With no window left nobody can paint.
        drop((first_own, last_own));
        assert!(order(None).unwrap_err().starts_with("There is no window"));

        // A picture that was asked of another canvas is not ordered of this one.
        let (page, mut own) = Page::new();
        let of = |meant: Meant| exports.order(&hub, None, &ids(&["#1"]), To::File, Some(&page), meant);
        assert!(of(Meant { doc: Some("another"), turn: None }).unwrap_err().contains("opened another canvas"));
        assert!(of(Meant { doc: None, turn: Some(hub.turn() + 1) }).unwrap_err().contains("opened another canvas"));
        assert_eq!(told(&mut own), None);
        assert!(of(Meant { doc: Some(&doc), turn: Some(hub.turn()) }).is_ok());
        assert_eq!(told(&mut own).map(|m| m["id"].clone()), Some(json!(6)));
    }
}
