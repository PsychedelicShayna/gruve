//! The assistant's tools for the other canvases, beyond listing and opening them: reading one without opening it,
//! carrying things between the open canvas and another, and keeping the groups. Part of the experiment with groups of
//! canvases, so they are in the registry only where the canvas was started with `--groups`.
//!
//! All of them need the grant for canvases, and each call is decided by `Authority` for the one canvas it names:
//! being in a group grants nothing. Whatever changes the open canvas needs painting to be allowed as well.
#![allow(dead_code, reason = "skeleton: the tools are built in the tools part")]

use serde_json::{Value, json};

use super::navigation;
use super::tools::{Finish, Host, Run, ToolSpec};
use crate::groups;
use crate::permissions::Operation;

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
                      words. Nothing is opened or changed.",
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
        description: "Copy or move a surface, or some things of it, between the open canvas and another one. Give \
                      `from` to bring something here, or `to` to send something there, never both. It arrives as a \
                      new surface.",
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
    // skeleton (tools): navigation's lines with the groups of each canvas, and the filter.
    let _ = (host, arguments);
    Err("The canvases cannot be listed by group yet.".into())
}

fn told(host: &Host, arguments: &Value) -> Result<String, String> {
    // skeleton (tools): `Library::peek`, every surface in words, a chat only as `CHAT`, cut at `LONGEST`.
    let _ = (host, arguments);
    Err("Reading another canvas is not built yet.".into())
}

/// Bound to the opening the words were said to (`Finish::turn`): after another canvas was opened, nothing is done.
fn transferred(host: &Host, arguments: Value, finish: Finish) {
    // skeleton (tools): copy, verify, and only then remove.
    let _ = (host, arguments, finish.turn());
    finish.done(Err("Nothing was moved: moving between canvases is not built yet.".into()));
}

fn organized(host: &Host, arguments: Value) -> Result<String, String> {
    // skeleton (tools): `groups::Change` from the arguments, then `Groups::change`.
    let _ = (host, arguments);
    Err("Nothing was changed: canvas groups are not built yet.".into())
}
