//! Everything the assistant is told, and how its tool calls are read.
//!
//! The conversation machine deals in facts. This crate turns them into the words of a prompt,
//! holds the assistant's instructions and tools, and turns tool calls back into facts. It
//! only transforms text: the caller supplies the random data mark and whatever has to be
//! looked up.

mod answers;
mod calls;
mod prompts;
mod schema;

use serde_json::Value;

pub use answers::{nothing_to_read, speaking, unknown_worker, worker_started};
pub use calls::{WorkerResult, read_call, read_result};
pub use prompts::{
    REPORT_LIMIT, Surroundings, WindowThen, WorkerFacts, offers_window_step, render,
};

/// The desktop operator has native NeoPi agents. Only the basic assistant
/// receives the older, fixed-purpose worker tool and its instructions.
pub const VOICE_INSTRUCTIONS: &str = include_str!("../prompts/number-one.md");
pub const INSTRUCTIONS: &str = concat!(
    include_str!("../prompts/number-one.md"),
    "\nUse `delegate` for web or image scouts and precisely timed desktop steps. ",
    "Hands jobs run exact steps only. Never ask them to choose a key or investigate. ",
    "Verify the result. `speak` can read the text a worker left by name.\n"
);

const TOOLS: &str = include_str!("../tools.json");
const RESULT_TOOL: &str = include_str!("../result.json");

/// The definitions of `report`, `speak` and `delegate`.
pub fn tools() -> Vec<Value> {
    serde_json::from_str(TOOLS).expect("tools.json is part of this crate")
}

/// The definition of `result`, with which a worker hands in its work.
pub fn result_tool() -> Value {
    serde_json::from_str(RESULT_TOOL).expect("result.json is part of this crate")
}

/// The assistant's name for a worker, such as `w1`.
fn worker_name(worker: gruve_events::WorkerId) -> String {
    format!("w{}", worker.0)
}
