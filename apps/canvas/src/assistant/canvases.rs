//! The assistant's tools for the other canvases, beyond listing and opening them: reading one without opening it,
//! carrying things between the open canvas and another, and keeping the groups. Part of the experiment with groups of
//! canvases, so they are in the registry only where the canvas was started with `--groups`.
//!
//! All of them need the grant for canvases, and each call is decided by `Authority` for the one canvas it names:
//! being in a group grants nothing. Whatever changes the open canvas needs painting to be allowed as well.

use serde_json::{Value, json};

use super::navigation;
use super::tools::{Finish, Host, Run, ToolSpec};
use crate::groups::{self, Change, Group, Groups};
use crate::names::Names;
use crate::permissions::{Decision, Operation};
use crate::stage::Stage;
use crate::transfer::{self, Carried};

pub const READ: &str = "canvas_read";
pub const TRANSFER: &str = "canvas_transfer";
pub const ORGANIZE: &str = "canvas_organize";

/// What `canvas_read` says of a chat surface, and all it says of one.
pub const CHAT: &str = "a chat, not shown to the assistant";
/// What it reads of one canvas at most, in characters. The answer says when it was cut.
pub const LONGEST: usize = 12_000;
/// The answer to a transfer that comes too late.
pub const ELSEWHERE: &str = "Nothing was moved: another canvas was opened after the person spoke. Wait for what they \
                             say next.";

/// The registry with the tools of this experiment. While it is off, the registry is what it was. While it is on,
/// `canvas_list` is the one that knows groups, in the place of navigation's, and the three others follow.
pub fn with(tools: Vec<ToolSpec>, hub: &crate::hub::Hub) -> Vec<ToolSpec> {
    if !groups::on(hub) {
        return tools;
    }
    let listing = |tool: ToolSpec| if tool.name == navigation::LIST { list() } else { tool };
    tools.into_iter().map(listing).chain([read(), transfer(), organize()]).collect()
}

/// `canvas_list {group?}`: navigation's list with the groups of each canvas, and only one group's canvases if asked.
/// It needs what navigation's needs, so there is one tool that lists and one question about it.
pub fn list() -> ToolSpec {
    ToolSpec {
        name: navigation::LIST,
        description: "List the person's canvases: the name to open each by, its title, what it holds, the groups it is \
                      in, and which one is open. With `group`, only the canvases of that group.",
        parameters: json!({
            "type": "object",
            "properties": {"group": {"type": "string", "description": "The name or id of a canvas group"}},
        }),
        needs: |_| (Operation::ReadCanvas, String::new()),
        run: Run::Host(|host, arguments, finish| finish.done(listed(host, &arguments).map(Into::into))),
    }
}

/// `canvas_read {canvas}`: what is on a canvas, in the words `canvas_look` gives, without opening it.
pub fn read() -> ToolSpec {
    ToolSpec {
        name: READ,
        description: "Read another of the person's canvases without opening it: every surface and thing on it, in \
                      words. Nothing is opened or changed. To have something of it on the open canvas, call \
                      `canvas_transfer` and do not paint it again by hand: only that brings it as it is.",
        parameters: json!({
            "type": "object",
            "properties": {"canvas": {"type": "string", "description": "The name of the canvas, from `canvas_list`"}},
            "required": ["canvas"],
        }),
        needs: |arguments| (Operation::ReadCanvas, canvas(arguments, "canvas")),
        run: Run::Host(|host, arguments, finish| finish.done(told(host, &arguments).map(Into::into))),
    }
}

/// `canvas_transfer {from? | to?, surface, things?, move?}`: exactly one of `from` and `to`, and the open canvas is
/// the other end. What `needs` says of a call, and what the call checks itself, is in `needed`.
pub fn transfer() -> ToolSpec {
    ToolSpec {
        name: TRANSFER,
        description: "Copy or move a surface, or some things of it, between the open canvas and another one, with \
                      neither canvas opened in place of the other. This is the way to do it whenever the person \
                      asks for something from another canvas here, or for something of this canvas there: do not \
                      paint it again by hand, and do not call `canvas_open` for it. Give `from` to bring something \
                      here, or `to` to send something there, never both. It arrives as a new surface. A move takes \
                      nothing away that was not named: if a link or a task would go with what is moved, the call is \
                      refused and says what to name as well.",
        parameters: json!({
            "type": "object",
            "properties": {
                "from": {"type": "string", "description": "The canvas to bring it from, by its name in `canvas_list`"},
                "to": {"type": "string", "description": "The canvas to send it to, by its name in `canvas_list`"},
                "surface": {"type": "string", "description": "The surface, on the canvas it is taken from"},
                "things": {"type": "array", "items": {"type": "string"}, "description": "Only these things of it, by id or number (`#3`). Leave it out for the whole surface"},
                "move": {"type": "boolean", "description": "Remove it where it came from, once it has arrived and is saved. Otherwise it is copied"},
            },
            "required": ["surface"],
        }),
        needs: needed,
        run: Run::Host(transferred),
    }
}

/// `canvas_organize {do, group?, canvas?, name?}`: one change to the groups, as `groups::Change` reads it.
pub fn organize() -> ToolSpec {
    ToolSpec {
        name: ORGANIZE,
        description: "Keep the person's canvas groups: create, rename or delete a group, add a canvas to one or \
                      remove it. A group is only a name for some canvases; deleting one deletes no canvas.",
        parameters: json!({
            "type": "object",
            "properties": {
                "do": {"type": "string", "enum": ["create", "rename", "delete", "add", "remove"]},
                "group": {"type": "string", "description": "The group, by name or id. Not for `create`"},
                "canvas": {"type": "string", "description": "The canvas, by its name in `canvas_list`, for `add` and `remove`"},
                "name": {"type": "string", "description": "The name, for `create` and `rename`"},
            },
            "required": ["do"],
        }),
        needs: |_| (Operation::OrganizeCanvases, String::new()),
        run: Run::Host(|host, arguments, finish| finish.done(organized(host, arguments).map(Into::into))),
    }
}

/// The canvas a call names in `field`, as the question shows it. Whatever the assistant wrote, this copes with it.
fn canvas(arguments: &Value, field: &str) -> String {
    arguments[field].as_str().unwrap_or_default().to_owned()
}

/// What a transfer asks the person about. The kind is the same for every call, as the registry needs it.
///
/// - `to`, copied or moved: `WriteCanvas` on that canvas, which is changed.
/// - `from`, copied: `ReadCanvas` on that canvas.
/// - `from`, moved: `WriteCanvas` on that canvas, which is changed. The call itself refuses if reading it is denied.
///
/// Whatever changes the open canvas (every `from`, and a `to` that moves) also needs painting to be simply allowed,
/// which the call checks itself: there is one question for a call.
fn needed(arguments: &Value) -> (Operation, String) {
    let moved = arguments["move"].as_bool().unwrap_or(false);
    match (arguments["from"].as_str(), arguments["to"].as_str()) {
        (Some(from), None) if !moved => (Operation::ReadCanvas, from.to_owned()),
        (Some(other), None) | (None, Some(other)) => (Operation::WriteCanvas, other.to_owned()),
        // Neither or both: the call is refused when it runs, and until then it is asked about as the stronger one.
        _ => (Operation::WriteCanvas, String::new()),
    }
}

fn listed(host: &Host, arguments: &Value) -> Result<String, String> {
    let groups = Groups::at(&host.hub).ok_or("This canvas keeps no groups.")?;
    let wanted = arguments["group"].as_str().map(str::trim).filter(|name| !name.is_empty());
    let (all, problem) = match groups.list() {
        Ok(all) => (all, None),
        // The canvases are there to be listed all the same. Only a list of one group cannot be given.
        Err(problem) if wanted.is_none() => (vec![], Some(problem.text())),
        Err(problem) => return Err(problem.text()),
    };
    let named = |groups: &[Group]| {
        let count = |group: &Group| match group.canvases.len() {
            0 => "empty".to_owned(),
            1 => "1 canvas".to_owned(),
            n => format!("{n} canvases"),
        };
        let names = groups.iter().map(|group| format!("\u{201c}{}\u{201d} ({})", group.name, count(group)));
        names.collect::<Vec<_>>().join(", ")
    };
    let only = match wanted {
        None => None,
        Some(name) => Some(groups.find(name).ok_or_else(|| {
            let there = if all.is_empty() { "There are no canvas groups yet.".into() } else { named(&all) };
            format!("{} The canvas groups: {there}", groups::Problem::NoGroup(name.into()).text())
        })?),
    };
    let within = |group: &Group, id: &str| group.canvases.iter().any(|canvas| canvas == id);
    let mut lines = Vec::new();
    if let Some(group) = &only {
        let none = if group.canvases.is_empty() { " It is empty." } else { "" };
        lines.push(format!("Only the canvases of the group \u{201c}{}\u{201d}.{none}", group.name));
    }
    lines.push(navigation::listed_with(host, |id| {
        if only.as_ref().is_some_and(|group| !within(group, id)) {
            return None;
        }
        let of: Vec<&str> = all.iter().filter(|group| within(group, id)).map(|group| group.name.as_str()).collect();
        Some(if of.is_empty() { String::new() } else { format!("; in {}", of.join(", ")) })
    }));
    lines.push(match (problem, all.is_empty()) {
        (Some(problem), _) => problem,
        (None, true) => format!("There are no canvas groups yet. `{ORGANIZE}` makes one."),
        (None, false) => format!("The canvas groups: {}. `{ORGANIZE}` changes them.", named(&all)),
    });
    Ok(lines.join("\n"))
}

fn told(host: &Host, arguments: &Value) -> Result<String, String> {
    let id = canvas(arguments, "canvas");
    if id.is_empty() {
        return Err(format!("`canvas` must be the name of a canvas, from `{}`", navigation::LIST));
    }
    let names = format!("Nothing was read. `{}` names the canvases there are.", navigation::LIST);
    let stage = host.hub.library().peek(&host.hub, &id).map_err(|problem| format!("{} {names}", problem.text()))?;
    Ok(described(&id, &stage))
}

/// A canvas in words: every surface with its things, as `canvas_look` tells them. Of a chat it says that it is one,
/// and nothing of what it is called or shows.
pub fn described(id: &str, stage: &Stage) -> String {
    if stage.surfaces.is_empty() {
        return format!("The canvas `{id}` is empty.");
    }
    let view: Vec<_> = stage.shown.iter().map(|id| format!("`{id}`")).collect();
    let mut parts = vec![format!("Canvas `{id}`: {} surfaces. In view: {}.", stage.surfaces.len(), view.join(", "))];
    for surface in &stage.surfaces {
        parts.push(if transfer::is_chat(surface) {
            format!("Surface `{}`: {CHAT}", surface.id)
        } else {
            surface.describe()
        });
    }
    let text = parts.join("\n\n");
    let all = text.chars().count();
    if all <= LONGEST {
        return text;
    }
    let cut: String = text.chars().take(LONGEST).collect();
    format!("{cut}\n\nThis was cut after {LONGEST} of {all} characters: the canvas holds more than one answer can.")
}

/// What a call of `canvas_transfer` asks for, once it is known to make sense.
struct Asked {
    /// The canvas that is not open.
    other: String,
    /// It comes to the open canvas (`from`), and is not sent from it (`to`).
    brings: bool,
    surface: String,
    things: Option<Vec<String>>,
    moves: bool,
}

impl Asked {
    /// Reads `from`, `to` and `move` the way `needed` does, so that the question was about what is done.
    fn read(arguments: &Value) -> Result<Self, String> {
        let (other, brings) = match (arguments["from"].as_str(), arguments["to"].as_str()) {
            (Some(from), None) => (from, true),
            (None, Some(to)) => (to, false),
            _ => return Err("give `from` to bring something here or `to` to send something there, never both".into()),
        };
        if other.is_empty() {
            return Err(format!("`from` or `to` must be the name of a canvas, from `{}`", navigation::LIST));
        }
        let surface = arguments["surface"].as_str().filter(|id| !id.is_empty());
        let surface = surface.ok_or("`surface` must be the id of a surface on the canvas it is taken from")?;
        let things = match &arguments["things"] {
            Value::Null => None,
            Value::Array(items) if !items.is_empty() && items.iter().all(Value::is_string) => {
                Some(items.iter().filter_map(Value::as_str).map(str::to_owned).collect())
            }
            _ => return Err("`things` must be a list of ids or numbers such as `#3`, or be left out".into()),
        };
        let moves = arguments["move"].as_bool().unwrap_or(false);
        Ok(Self { other: other.to_owned(), brings, surface: surface.to_owned(), things, moves })
    }
}

/// Bound to the opening the words were said to (`Finish::turn`): after another canvas was opened, nothing is done.
fn transferred(host: &Host, arguments: Value, finish: Finish) {
    let turn = finish.turn();
    // No canvas is opened or made from the first step to the last, so both ends stay what they were.
    let result = host.hub.library().steady(|| carried_over(host, &arguments, turn));
    finish.done(result.map(Into::into));
}

fn nothing(why: impl std::fmt::Display) -> String {
    let why = why.to_string();
    let why = why.trim_end_matches('.');
    format!("Nothing was moved or copied: {why}.")
}

/// The whole of a transfer, in the order that loses nothing: take up, put down, save, read back, and only then take
/// away where it came from. Whatever fails before the last step leaves the source as it was.
fn carried_over(host: &Host, arguments: &Value, turn: Option<u64>) -> Result<String, String> {
    let (hub, library) = (&host.hub, host.hub.library());
    let Some(turn) = turn.filter(|turn| *turn == hub.turn()) else { return Err(ELSEWHERE.into()) };
    let Asked { other, brings, surface, things, moves } = Asked::read(arguments).map_err(nothing)?;
    if hub.doc().0 == other {
        return Err(nothing(format!("`{other}` is the canvas that is open, and the other end has to be another one")));
    }
    // Whatever changes the open canvas paints on it. The question was about the other canvas.
    let may = |operation, resource: &str| host.authority.authorize(operation, resource);
    if (brings || moves) && may(Operation::Paint, "") != Decision::Allow {
        return Err(nothing("painting on this canvas is not simply allowed, and this would change it"));
    }
    if brings && moves && may(Operation::ReadCanvas, &other) == Decision::Deny {
        return Err(nothing(format!("the person does not let `{other}` be read")));
    }
    let names = format!("`{}` names the canvases there are", navigation::LIST);
    // Locked from here to the end, so no other canvas changes that file meanwhile.
    let there = library.closed(hub, &other).map_err(|problem| nothing(format!("{} {names}", problem.text())))?;
    let file = |id: &str| library.path(id).ok_or_else(|| nothing(crate::library::Problem::Unsaved.text()));
    let (here_file, there_file) = (file(&hub.doc().0)?, file(&other)?);
    let (things, whole) = (things.as_deref(), things.is_none());

    if brings {
        let carried = transfer::carry(&there.stage, &surface, things).map_err(nothing)?;
        // Before anything is written: what that canvas would be without it, and that nothing else would go with it.
        let rest = if moves { Some(transfer::without(&there.stage, &carried, whole).map_err(nothing)?) } else { None };
        transfer::bring_pictures(&there_file, &here_file, &carried.pictures).map_err(nothing)?;
        // What a move brings is the only one there is in a moment, so undo here must not be able to take it away.
        let adopted = match hub.adopt(turn, &carried, moves) {
            Ok(adopted) => adopted,
            Err(None) => return Err(ELSEWHERE.into()),
            Err(Some(why)) => return Err(nothing(why)),
        };
        let came = format!(
            "{} on this canvas now, as the surface `{}`.{} It is in view, beside what was there.",
            what(&carried, whole, &format!("`{other}`")),
            adopted.surface,
            beside(&carried, &adopted.renamed),
        );
        let arrived = transfer::arrived(&hub.stage(), &adopted.surface, &carried);
        let kept = match (&adopted.unsaved, arrived) {
            (Some(unsaved), _) => Err(unsaved.clone()),
            (None, Err(why)) => Err(format!("It could not be found here as it was sent: {why}.")),
            (None, Ok(())) => Ok(()),
        };
        return Ok(match (kept, rest) {
            (Ok(()), None) => format!("Copied. {came}"),
            (Err(why), None) => format!("Copied. {came} {why}"),
            // The arrival ended the undo history as a move does, also when it turns out to be a copy.
            (Err(why), Some(_)) => format!(
                "Copied, not moved. {came} {why} Undo here does not reach behind its arrival. So it stays on `{other}` \
                 as well."
            ),
            (Ok(()), Some(rest)) => match crate::hub::keep(&there_file, there.tag.as_deref(), &rest) {
                // Undo is this canvas's own and puts nothing back into the other file, so it stops at this arrival.
                Ok(()) => format!(
                    "Moved. {came} It is gone from `{other}`. Undo here does not take it away again, and neither \
                     what was done before it: move it back instead, if the person wants that."
                ),
                Err(error) => format!(
                    "Copied, not moved. {came} It stays on `{other}` as well, because that canvas could not be saved: \
                     {error:#}. Undo here does not reach behind its arrival."
                ),
            },
        });
    }

    let stage = hub.stage();
    let carried = transfer::carry(&stage, &surface, things).map_err(nothing)?;
    let seen = stage.surface(&carried.surface.id).cloned().ok_or_else(|| nothing("the surface is gone"))?;
    if moves {
        transfer::without(&stage, &carried, whole).map_err(nothing)?;
    }
    let landed = transfer::land(&there.stage, &Names::of(&there.stage), &carried).map_err(nothing)?;
    transfer::bring_pictures(&here_file, &there_file, &carried.pictures).map_err(nothing)?;
    crate::hub::keep(&there_file, there.tag.as_deref(), &landed.stage)
        .map_err(|error| nothing(format!("`{other}` could not be saved: {error:#}")))?;
    let went = format!(
        "{} on `{other}` now, as the surface `{}`.{}",
        what(&carried, whole, "this canvas"),
        landed.surface,
        beside(&carried, &landed.renamed),
    );
    // Read from its file, which is what the person will open.
    let back = library.peek(hub, &other).map_err(|problem| problem.text());
    let back = back.and_then(|stage| transfer::arrived(&stage, &landed.surface, &carried));
    Ok(match (back, moves) {
        (Ok(()), false) => format!("Copied. {went}"),
        (Err(why), false) => format!("Copied. {went} It could not be read back as it was sent: {why}."),
        (Err(why), true) => format!(
            "Copied, not moved. {went} It could not be read back as it was sent ({why}), so it stays here as well."
        ),
        (Ok(()), true) => match hub.part_with(turn, &seen, &carried, whole) {
            Ok(_) => format!("Moved. {went} It is gone from this canvas, and undo brings it back here."),
            Err(why) => {
                let why = why.unwrap_or_else(|| "another canvas was opened".into());
                format!("Copied, not moved. {went} It stays here as well: {}.", why.trim_end_matches('.'))
            }
        },
    })
}

/// What crossed and from where, as the beginning of a sentence that goes on with where it is now.
fn what(carried: &Carried, whole: bool, from: &str) -> String {
    let surface = &carried.surface;
    if whole {
        let (module, title, things) = (&surface.module, &surface.title, surface.things.len());
        return format!("The surface `{}` of {from} ({module} {title:?}, {things} things) is", surface.id);
    }
    let ids: Vec<_> = carried.asked.iter().map(|id| format!("`{id}`")).collect();
    let are = if ids.len() == 1 { "is" } else { "are" };
    format!("{} from the surface `{}` of {from} {are}", ids.join(", "), surface.id)
}

/// What crossed without being asked for, and what is called otherwise where it arrived.
fn beside(carried: &Carried, renamed: &[(String, String)]) -> String {
    let mut text = String::new();
    if !carried.along.is_empty() {
        let ids: Vec<_> = carried.along.iter().map(|id| format!("`{id}`")).collect();
        text += &format!(" A copy of {} came along, because what was asked for cannot be without it.", ids.join(", "));
    }
    for shown in &carried.shown {
        let new = renamed.iter().find(|(old, _)| *old == shown.id).map_or(&shown.id, |(_, new)| new);
        text += &format!(" The surface `{}` that it shows came with it as a copy, as `{new}`.", shown.id);
    }
    text
}

/// How `canvas_organize` is called, for a call that is not one of these.
const HOW: &str = "`do` must be `create` (with `name`, and with `canvas` to put one in it), `rename` (with `group` \
                   and `name`), `delete` (with `group`), `add` or `remove` (with `group` and `canvas`).";

fn organized(host: &Host, arguments: Value) -> Result<String, String> {
    let groups = Groups::at(&host.hub).ok_or("This canvas keeps no groups.")?;
    // What was left empty was left out.
    let mut given = arguments.as_object().cloned().unwrap_or_default();
    given.retain(|_, value| !value.is_null() && value.as_str() != Some(""));
    let change: Change =
        serde_json::from_value(Value::Object(given)).map_err(|_| format!("Nothing was changed. {HOW}"))?;
    let done = groups.change(change.clone()).map_err(|problem| format!("Nothing was changed. {}", problem.text()))?;
    // The group as it is called now, whatever it was asked for by.
    let now = |asked: &str| done.group.as_ref().map_or(asked, |group| &group.name).to_owned();
    Ok(match &change {
        Change::Create { name, canvas: Some(canvas) } => {
            format!("There is a canvas group \u{201c}{}\u{201d} now, with `{canvas}` in it.", now(name))
        }
        Change::Create { name, canvas: None } => {
            format!("There is a canvas group \u{201c}{}\u{201d} now. It is empty.", now(name))
        }
        Change::Rename { group, name } => {
            format!("The canvas group \u{201c}{group}\u{201d} is called \u{201c}{}\u{201d} now.", now(name))
        }
        Change::Delete { group } => {
            format!("The canvas group \u{201c}{group}\u{201d} is gone. Every canvas that was in it is kept.")
        }
        Change::Add { group, canvas } => {
            format!("`{canvas}` is in the canvas group \u{201c}{}\u{201d} now.", now(group))
        }
        Change::Remove { group, canvas } => {
            format!("`{canvas}` is no longer in the canvas group \u{201c}{}\u{201d}.", now(group))
        }
    })
}
