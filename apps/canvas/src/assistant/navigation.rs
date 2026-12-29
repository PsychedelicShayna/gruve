//! The assistant's way to the other canvases: one tool that lists them and one that opens one. Both need the grant
//! for canvases, so by default they are neither offered nor carried out. Surfaces of the open canvas need no tool of
//! their own: `canvas_paint` shows them.

use serde_json::{Value, json};

use super::tools::{Host, Run, ToolSpec};
use crate::library::Came;
use crate::permissions::Operation;

pub const LIST: &str = "canvas_list";
pub const OPEN: &str = "canvas_open";

/// What follows an opening. The words that are being answered were said to the canvas that was put away, so nothing
/// more is painted in the same answer: neither there nor on the one that came.
const AFTER: &str = "Nothing more is painted in this answer: `canvas_paint` is refused until the person speaks again, \
                     because their words were said to the canvas that was put away. Tell them in one sentence that \
                     it is open.";

/// The answer to an opening that comes too late.
pub const OVERTAKEN: &str = "The person has opened a canvas themselves since they said that, so nothing was opened. \
                             Wait for what they say next.";

pub fn list() -> ToolSpec {
    ToolSpec {
        name: LIST,
        description: "List the person's canvases: the name to open each by, its title, what it holds, and which one is open.",
        parameters: json!({"type": "object", "properties": {}}),
        needs: |_| (Operation::ReadCanvas, String::new()),
        run: Run::Host(|host, _, finish| finish.done(Ok(listed(host).into()))),
    }
}

pub fn open() -> ToolSpec {
    ToolSpec {
        name: OPEN,
        description: "Open another of the person's canvases in place of this one, for the person too. Call it alone, \
                      and only when the person asks for another canvas. It answers with what is on that canvas.",
        parameters: json!({
            "type": "object",
            "properties": {"canvas": {"type": "string", "description": "The name of the canvas, from `canvas_list`"}},
            "required": ["canvas"],
        }),
        needs: |arguments| (Operation::OpenCanvas, arguments["canvas"].as_str().unwrap_or_default().to_owned()),
        // It needs to know which opening the words were said to, and that is with the conversation.
        run: Run::Inside,
    }
}

fn listed(host: &Host) -> String {
    let list = host.hub.library().read(&host.hub);
    let mut lines = Vec::new();
    for canvas in list["canvases"].as_array().into_iter().flatten() {
        let (id, title) = (canvas["id"].as_str().unwrap_or_default(), canvas["title"].as_str().unwrap_or_default());
        if !canvas["problem"].is_null() {
            lines.push(format!("- `{id}`: cannot be opened"));
            continue;
        }
        let kinds: Vec<&str> = canvas["kinds"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let kinds = if kinds.is_empty() { "empty".to_owned() } else { kinds.join(", ") };
        let open = if list["active"] == canvas["id"] { "; open now" } else { "" };
        let (surfaces, things) = (&canvas["surfaces"], &canvas["things"]);
        lines.push(format!("- `{id}` {title:?}: {kinds}; {surfaces} surfaces, {things} things{open}"));
    }
    lines.push(format!(
        "The most recent comes first. Open one with `{OPEN}`. The surfaces of the open canvas are no canvases: show \
         them with `canvas_paint`."
    ));
    lines.join("\n")
}

/// Opens the canvas if `may` says so of the opening that is there when it comes to it. Also gives the opening this
/// led to, if it opened one: the assistant may go on from there, and from no opening that a person made.
pub fn opened(host: &Host, arguments: &Value, may: impl FnOnce(u64) -> bool) -> (Result<String, String>, Option<u64>) {
    let Some(id) = arguments["canvas"].as_str().filter(|id| !id.is_empty()) else {
        return (Err(format!("`canvas` must be the name of a canvas, from `{LIST}`")), None);
    };
    match host.hub.library().open_from(&host.hub, id, may) {
        Ok(Came::Overtaken) => (Err(OVERTAKEN.into()), None),
        Ok(Came::Already(_)) => (Ok(format!("That canvas is open already.\n{}", host.hub.look())), None),
        Ok(Came::Led(turn, title)) => {
            // Home has done what it was there for, as when the person opens one.
            host.hub.tell(json!({"type": "do", "what": "no-home"}));
            let look = host.hub.look();
            // Openings only count up, so what was read is of this one if it is still the one that is there.
            if host.hub.turn() != turn {
                return (
                    Ok(format!("Opened {title:?}, and the person has opened another canvas since. {AFTER}")),
                    Some(turn),
                );
            }
            (Ok(format!("Opened {title:?}. {AFTER}\n{look}")), Some(turn))
        }
        Err(problem) => {
            (Err(format!("{} Nothing was opened. `{LIST}` names the canvases there are.", problem.text())), None)
        }
    }
}
