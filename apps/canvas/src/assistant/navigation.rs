//! The assistant's way to the other canvases: one tool that lists them and one that opens one. Both need the grant
//! for canvases, so by default they are neither offered nor carried out. Surfaces of the open canvas need no tool of
//! their own: `canvas_paint` shows them.

use serde_json::{Value, json};

use super::tools::{Host, Run, ToolSpec};
use crate::library::Came;
use crate::permissions::Operation;

pub const LIST: &str = "canvas_list";
pub const OPEN: &str = "canvas_open";

/// What follows an opening that the assistant made itself: the rest of that answer is for the canvas that came, so
/// "open the budget and add a note" works in one sentence. What it wrote before the canvas was there is not.
const AFTER: &str = "What you paint from here on in this answer goes on this canvas, if the person asked for that. \
                     A call you wrote before it was open is refused: write it again. Tell them in one sentence \
                     that it is open.";

/// The same when the person has opened yet another canvas since: then nothing of this answer is for it.
const LEFT: &str = "Nothing more is painted in this answer: `canvas_paint` is refused until the person speaks again, \
                    because their words were said to a canvas that was put away.";

/// What a paint call hears that was written before the canvas was open which its own answer opened since.
pub const EARLY: &str = "This was written before the canvas you opened was there, so nothing was painted. Write it \
                         again now: it is painted on the canvas that is open.";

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
        description: "Open another of the person's canvases in place of this one, for the person too. Call it only \
                      when the person asks for another canvas, and before anything you paint there, never in one \
                      step with it. It answers with what is on that canvas.",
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
    listed_with(host, |_| Some(String::new()))
}

/// The list, for whoever knows more about the canvases. `more` says what follows the line of a canvas, by its name,
/// or leaves that canvas out with `None`.
pub(super) fn listed_with(host: &Host, more: impl Fn(&str) -> Option<String>) -> String {
    let list = host.hub.library().read(&host.hub);
    let mut lines = Vec::new();
    for canvas in list["canvases"].as_array().into_iter().flatten() {
        let (id, title) = (canvas["id"].as_str().unwrap_or_default(), canvas["title"].as_str().unwrap_or_default());
        let Some(more) = more(id) else { continue };
        if !canvas["problem"].is_null() {
            lines.push(format!("- `{id}`: cannot be opened{more}"));
            continue;
        }
        let kinds: Vec<&str> = canvas["kinds"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let kinds = if kinds.is_empty() { "empty".to_owned() } else { kinds.join(", ") };
        let open = if list["active"] == canvas["id"] { "; open now" } else { "" };
        let (surfaces, things) = (&canvas["surfaces"], &canvas["things"]);
        lines.push(format!("- `{id}` {title:?}: {kinds}; {surfaces} surfaces, {things} things{open}{more}"));
    }
    lines.push(format!(
        "The most recent comes first. Open one with `{OPEN}`. The surfaces of the open canvas are no canvases: show \
         them with `canvas_paint`."
    ));
    lines.join("\n")
}

/// Opens the canvas if `may` says so of the opening that is there when it comes to it. Also gives the opening this
/// led to, if it opened one: the assistant may go on from there, and from no opening that a person made.
/// Whether a call may open a canvas over the opening that is there `now`. `turn` is the opening its words were said
/// to. `led` is the last opening the assistant made itself, after the opening that the words of that call were said
/// to: it counts only for the same words, so that an older answer cannot go on from where a newer one led.
pub fn may(turn: u64, led: Option<(u64, u64)>, now: u64) -> bool {
    now == turn || led == Some((turn, now))
}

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
            // It reads below what is on that canvas, so the news that someone opened it is not for it.
            host.hub.led(turn);
            let look = host.hub.look();
            // Openings only count up, so what was read is of this one if it is still the one that is there.
            if host.hub.turn() != turn {
                return (
                    Ok(format!("Opened {title:?}, and the person has opened another canvas since. {LEFT}")),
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

#[cfg(test)]
mod tests {
    use super::may;

    #[test]
    fn an_opening_the_assistant_made_counts_only_for_the_words_that_led_to_it() {
        // Said to opening 1, and nothing was opened since.
        assert!(may(1, None, 1));
        // The person opened 2 since.
        assert!(!may(1, None, 2));
        // The answer to those words opened 2 itself, and goes on from there, but not from 3, which the person made.
        assert!(may(1, Some((1, 2)), 2));
        assert!(!may(1, Some((1, 2)), 3));
        // The person opened 2, and the answer to what they said there opened 3. Older words, said to 1, are overtaken.
        assert!(!may(1, Some((2, 3)), 3));
        assert!(may(2, Some((2, 3)), 3));
    }
}
