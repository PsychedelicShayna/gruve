//! Everything the assistant is told, and how its tool calls are read.
//!
//! The conversation machine deals in facts. This crate turns them into the words of a prompt,
//! holds the assistant's instructions and tools, and turns tool calls back into facts. It
//! only transforms text: the caller supplies the random data mark and whatever has to be
//! looked up.

use serde_json::Value;

/// The system prompt of the assistant that directs.
pub const INSTRUCTIONS: &str = include_str!("../prompts/number-one.md");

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
