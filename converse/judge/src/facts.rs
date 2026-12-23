//! What the judge is told, in the form in which the model reads it.
//!
//! These types hold a person's words. They cannot be printed with `{:?}`, so that the words do
//! not end up in a log by accident.

use gruve_events::{Began, Report};
use serde::{Serialize, Serializer};
use serde_json::Value;

/// How many earlier orders and reports are passed on.
const MOST_EARLIER: usize = 6;

/// How many characters all of them may have together.
const MOST_EARLIER_CHARACTERS: usize = 2_000;

fn render_report(report: &Report) -> String {
    let state = match serde_json::to_value(report.state) {
        Ok(Value::String(name)) => name,
        other => unreachable!("states are written as plain names, not {other:?}"),
    };
    format!("{state}: {}", report.note)
}

fn write_waiting<S: Serializer>(waits_for: &Option<Report>, to: S) -> Result<S::Ok, S::Error> {
    waits_for.as_ref().map(render_report).serialize(to)
}

/// Something that happened before in the same conversation.
pub enum Earlier {
    Order(String),
    Report(Report),
}

impl Earlier {
    fn render(&self) -> String {
        match self {
            Earlier::Order(text) => format!("order: {text}"),
            Earlier::Report(report) => format!("report: {}", render_report(report)),
        }
    }
}

/// Passes on the newest entries. The oldest of them is cut where the room ends.
fn write_earlier<S: Serializer>(earlier: &[Earlier], to: S) -> Result<S::Ok, S::Error> {
    let mut room = MOST_EARLIER_CHARACTERS;
    let mut passed_on = Vec::new();

    for entry in earlier.iter().rev().take(MOST_EARLIER) {
        let line: String = entry.render().chars().take(room).collect();
        if line.is_empty() {
            break;
        }
        room -= line.chars().count();
        passed_on.push(line);
    }

    passed_on.reverse();
    passed_on.serialize(to)
}

fn write_beginning<S: Serializer>(began: &Began, to: S) -> Result<S::Ok, S::Error> {
    to.serialize_str(match began {
        Began::Wake(_) => "wake",
        Began::Window(_) => "window",
        Began::Continuation(_) => "continuation",
        Began::Key => "key",
        Began::Typed => "typed",
        Began::Released => "released",
    })
}

/// What was said, and when.
#[derive(Serialize)]
pub struct Heard {
    /// The last report, if it waits for the person.
    #[serde(serialize_with = "write_waiting")]
    pub assistant_waits_for: Option<Report>,
    /// Oldest first. Only the newest are passed on.
    #[serde(serialize_with = "write_earlier")]
    pub earlier: Vec<Earlier>,
    #[serde(serialize_with = "write_beginning")]
    pub started_by: Began,
    /// Everything recognised since the start.
    pub utterance: String,
    pub silence_ms: u32,
    pub pc_is_playing_sound: bool,
}

/// A step on the desktop that the assistant proposes.
#[derive(Serialize)]
pub struct DeskStep {
    /// The person's words as they were heard.
    pub said: String,
    /// What GRUVE itself knows about the step, never what the assistant calls it.
    pub action: String,
    /// Title and program.
    pub window: String,
}
