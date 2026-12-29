//! The tools the assistant can call. Each says what a call does and to what, so that the conversation can ask
//! `Authority` before anything is carried out. A tool never has to ask for that itself.
//!
//! A new tool is a `fn tool() -> ToolSpec` in a file of its own, and one line in `all`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::hub::Hub;
use crate::permissions::{Authority, Decision, Operation};
use crate::settings::Settings;

pub const PAINT: &str = "canvas_paint";
pub const LOOK: &str = "canvas_look";

pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub parameters: Value,
    /// What this call does, and to what, from its arguments. Those are whatever the assistant wrote, so this must cope
    /// with anything. It is also asked with `null`, to learn whether the tool may be offered at all, so the kind of the
    /// operation must not depend on the arguments.
    pub needs: fn(&Value) -> (Operation, String),
    pub run: Run,
}

impl ToolSpec {
    /// Whether every call of this tool would be refused as things are: its kind is switched off, or the person said
    /// "never" to all it can be called for. Then it is not offered, instead of offered and refused each time.
    /// A tool that names what it acts on, such as a canvas, is refused only for what was named, and stays.
    pub fn refused(&self, authority: &Authority) -> bool {
        self.reach().iter().all(|(operation, resource)| authority.authorize(*operation, resource) == Decision::Deny)
    }

    /// What its calls can need, as far as its parameters tell: with no arguments, with each choice of a parameter
    /// that has choices, and with some text for each one that takes any text, which stands for all that was not
    /// asked about.
    fn reach(&self) -> Vec<(Operation, String)> {
        let mut all = vec![(self.needs)(&Value::Null)];
        for (name, property) in self.parameters["properties"].as_object().into_iter().flatten() {
            if property["type"] != "string" {
                continue;
            }
            let any = || vec![json!("\u{1}anything")];
            let values = property["enum"].as_array().cloned().unwrap_or_else(any);
            let with = |value| Value::Object(serde_json::Map::from_iter([(name.clone(), value)]));
            all.extend(values.into_iter().map(|value| (self.needs)(&with(value))));
        }
        all
    }
}

pub enum Run {
    /// Painting, looking and opening a canvas, which need what the conversation knows.
    Inside,
    /// Anything else. It answers through `Finish`, now or later.
    Host(fn(&Host, Value, Finish)),
}

/// What a tool can reach. A lane adds a field for a service of its own.
pub struct Host {
    pub hub: Arc<Hub>,
    pub authority: Arc<Authority>,
    pub settings: Arc<Settings>,
    /// The way into the conversation that this tool is called from.
    pub(super) asks: mpsc::WeakUnboundedSender<super::Ask>,
}

impl Host {
    /// Sends the assistant a command of its protocol, as `Assistant::command` does.
    pub fn command(&self, payload: Value) -> impl Future<Output = Result<Value, super::Refusal>> + Send + 'static {
        super::command(self.asks.upgrade(), payload)
    }
}

/// What a tool answers.
#[derive(Debug, Default, PartialEq)]
pub struct Reply {
    pub text: String,
    pub pictures: Vec<Picture>,
}

#[derive(Debug, PartialEq)]
pub struct Picture {
    /// Such as `image/png`.
    pub mime: &'static str,
    pub base64: String,
}

impl From<String> for Reply {
    fn from(text: String) -> Self {
        Self { text, pictures: vec![] }
    }
}

impl From<&str> for Reply {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

/// What a call came to, by its number among all the calls that tools carried out.
pub type Finished = (u64, Result<Reply, String>);

/// The way to answer one call. It can be moved into a task, or kept until a page replies. Dropped without an answer, it
/// answers with an error, so that the assistant never waits for nothing.
pub struct Finish {
    call: Option<u64>,
    finished: mpsc::UnboundedSender<Finished>,
    cancelled: Arc<AtomicBool>,
    turn: Option<u64>,
}

impl Finish {
    pub(super) fn new(call: u64, finished: mpsc::UnboundedSender<Finished>, cancelled: Arc<AtomicBool>) -> Self {
        Self { call: Some(call), finished, cancelled, turn: None }
    }

    /// Says which opening of a document the words that this call answers were said to.
    pub(super) fn said_to(mut self, turn: u64) -> Self {
        self.turn = Some(turn);
        self
    }

    /// The opening of a document, from `Hub::turn`, that the words were said to. A tool that acts on the open canvas
    /// must refuse when another one was opened since, because the call is about the one the person spoke of.
    pub fn turn(&self) -> Option<u64> {
        self.turn
    }

    pub fn done(mut self, result: Result<Reply, String>) {
        if let Some(call) = self.call.take() {
            let _ = self.finished.send((call, result));
        }
    }

    /// Nobody waits for the answer any more: the person stopped, the assistant gave up or is gone, or it took too long.
    /// Work that goes on after this is wasted, and whatever it answers is thrown away. A tool that takes its time
    /// must look here before it does anything that cannot be taken back.
    #[allow(dead_code, reason = "the first tool that works for a while comes with another lane")]
    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
}

impl Drop for Finish {
    fn drop(&mut self) {
        if let Some(call) = self.call.take() {
            let _ = self.finished.send((call, Err("The tool gave no answer.".into())));
        }
    }
}

/// Every tool there is. Which of them the assistant is offered depends on what the person has granted.
pub fn all() -> Vec<ToolSpec> {
    vec![
        paint(),
        look(),
        super::navigation::list(),
        super::navigation::open(),
        super::eyes::measure_tool(),
        super::eyes::picture_tool(),
        super::export::tool(),
        super::session_context::tool(),
    ]
}

fn paint() -> ToolSpec {
    ToolSpec {
        name: PAINT,
        description: "Change the canvas. The person sees each edit as soon as you have written it.",
        parameters: json!({
            "type": "object",
            "properties": {
                "surface": {"type": "string", "description": "The surface these edits are for. Leave it out only if the first edit opens one"},
                "edits": {"type": "array", "items": {"type": "object", "additionalProperties": true}, "description": "Edits, in order"},
            },
            "required": ["edits"],
        }),
        needs: |_| (Operation::Paint, String::new()),
        run: Run::Inside,
    }
}

fn look() -> ToolSpec {
    ToolSpec {
        name: LOOK,
        description: "Read the canvas: every thing in view with its number, content and position.",
        parameters: json!({
            "type": "object",
            "properties": {"surface": {"type": "string", "description": "A surface that is not in view"}},
        }),
        needs: |_| (Operation::Look, String::new()),
        run: Run::Inside,
    }
}
