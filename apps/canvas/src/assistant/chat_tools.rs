//! The assistant's tools for chats: turning a page, and copying rows to a surface. An experiment.
//!
//! Neither tool shows the assistant a message. It names rows by the numbers the person said, and learns what a row says
//! only when it has become a task on the canvas, which is the person's own. Rows are taken from the page the person saw
//! when they spoke, or not at all.

// skeleton: the parts that call this are built at the same time. Remove when they are joined.
#![allow(dead_code)]

use serde_json::{Value, json};

use super::Pointed;
use super::neopi::Tool;
use crate::feeds::Feeds;
use crate::hub::Hub;
use crate::modules::chat;
use crate::stage::Surface;

pub const PAGE: &str = "chat_page";
pub const COPY: &str = "chat_copy";

/// Whether a call is for this file.
pub fn is(tool: &str) -> bool {
    tool == PAGE || tool == COPY
}

/// The tools, or none where no feed was started.
pub fn tools(feeds: &Feeds) -> Vec<Tool> {
    if !feeds.on() {
        return Vec::new();
    }
    let chat = json!({"type": "string", "description": "The chat surface. Leave it out if only one is in view"});
    vec![
        Tool {
            name: PAGE,
            description: "Turn the page of a chat. Its pages never turn by themselves.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "chat": chat.clone(),
                    "to": {"type": "string", "enum": ["latest", "earlier", "later", "open"]},
                    "row": {"type": "integer", "description": "With `open`: the row to show in full"},
                },
                "required": ["to"],
            }),
        },
        Tool {
            name: COPY,
            description: "Copy rows of the chat page the person sees to a kanban surface, one task for each row.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "chat": chat,
                    "rows": {"type": "array", "items": {"type": "integer"}, "description": "The numbers the person said"},
                    "surface": {"type": "string", "description": "The kanban surface the tasks go to"},
                    "column": {"type": "string", "description": "A column there. Left out: the first one"},
                },
                "required": ["rows", "surface"],
            }),
        },
    ]
}

/// What the assistant is told about these tools, after the section about the module. Nothing where no feed was started.
// skeleton (tools): the words about the two tools, and that a result is said as it is, are to come.
pub fn guide(feeds: &Feeds) -> String {
    if feeds.on() { chat::guide() } else { String::new() }
}

/// The chat page on one surface, as it was when the person spoke.
#[derive(Clone, Debug, PartialEq)]
pub struct SeenPage {
    pub surface: String,
    pub feed: String,
    /// `Page::rev` at that moment.
    pub rev: u64,
    /// The ids of the messages they pointed at on it.
    pub pointed: Vec<String>,
}

/// What the person saw of every chat when their words arrived. A call acts on this, and never on what is there when the
/// call is made.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
    /// What they said, if it came as words. From a live conversation it does not.
    pub words: Option<String>,
    /// One for each chat in view, in the order of the view.
    pub pages: Vec<SeenPage>,
}

/// Notes the pages in view. Called when the person's words arrive, and when the assistant catches up with what words
/// from a live conversation were about.
pub fn note(hub: &Hub, view: &[String], pointed: &[Pointed], words: Option<&str>) -> Seen {
    let (stage, feeds) = (hub.picture(), hub.feeds());
    let page = |surface: &Surface| {
        let feed = chat::feed_of(surface)?;
        let on_it = pointed.iter().filter(|p| p.surface == surface.id);
        Some(SeenPage {
            surface: surface.id.clone(),
            feed: feed.to_owned(),
            rev: feeds.page(&surface.id, feed).rev,
            pointed: on_it.filter_map(|p| p.part.clone()).collect(),
        })
    };
    let pages = view.iter().filter_map(|id| stage.surface(id)).filter_map(page).collect();
    Seen { words: words.map(str::to_owned), pages }
}

/// Carries out a call of one of the tools. The answer is the sentence for the voice, whether it worked or not.
// skeleton (tools): refuses everything.
pub fn call(_hub: &Hub, _seen: &Seen, tool: &str, _arguments: &Value) -> Result<String, String> {
    Err(format!("`{tool}` cannot be used yet"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feeds::tests::filled;

    #[test]
    fn the_tools_are_only_there_with_a_feed() {
        assert!(tools(&Feeds::default()).is_empty());
        assert!(guide(&Feeds::default()).is_empty());
        let names: Vec<_> = tools(&filled("team", &[])).iter().map(|tool| tool.name).collect();
        assert_eq!(names, [PAGE, COPY]);
        assert!(names.iter().all(|name| is(name)) && !is("canvas_paint"));
        assert!(guide(&filled("team", &[])).contains("## chat"));
    }
}
