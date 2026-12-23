//! Turns NeoPi's frames into events. It only reads: it has no clock and sends nothing.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gruve_events::{CallId, Event, Problem, PromptId, Tool};
use gruve_orders::read_call;
use serde_json::Value;
use tokio::time::Instant;

use crate::problems::{is_usage_problem, name_problem, name_prompt_problem};

/// The events that are read here. NeoPi sends no others.
pub const WANTED_EVENTS: [&str; 9] = [
    "agent_start",
    "agent_end",
    "message_update",
    "message_end",
    "tool_execution_start",
    "tool_execution_end",
    "auto_retry_start",
    "auto_retry_end",
    "retry_fallback_applied",
];

const BETWEEN_SIGNS_OF_LIFE: Duration = Duration::from_secs(1);

/// The name of a prompt on the wire.
pub fn name_prompt(prompt: PromptId) -> String {
    format!("prompt-{}", prompt.0)
}

fn find_prompt(frame: &Value) -> Option<PromptId> {
    let number = frame["id"].as_str()?.strip_prefix("prompt-")?;
    number.parse().ok().map(PromptId)
}

fn text_of(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// The turn that is going on.
#[derive(Default)]
struct Turn {
    /// The text of its newest message.
    text: String,
    error: Option<Problem>,
}

#[derive(Default)]
pub struct Listener {
    /// Sent, and neither accepted nor refused.
    sent: HashSet<PromptId>,
    /// Accepted, and not done.
    accepted: HashSet<PromptId>,
    turn: Option<Turn>,
    /// Calls that wait for an answer, with the name under which NeoPi expects it.
    calls: HashMap<CallId, String>,
    last_sign_of_life: Option<Instant>,
}

impl Listener {
    pub fn expect(&mut self, prompt: PromptId) {
        self.sent.insert(prompt);
    }

    /// The name under which NeoPi expects the answer, or nothing if it no longer waits.
    pub fn take_call(&mut self, call: &CallId) -> Option<String> {
        self.calls.remove(call)
    }

    pub fn read(&mut self, frame: &Value, now: Instant) -> Vec<Event> {
        let mut events = vec![];

        let is_due = self
            .last_sign_of_life
            .is_none_or(|last| now - last >= BETWEEN_SIGNS_OF_LIFE);
        if is_due {
            self.last_sign_of_life = Some(now);
            events.push(Event::AgentAlive);
        }

        match text_of(&frame["type"]) {
            "response" => self.read_response(frame, &mut events),
            "prompt_result" => events.extend(self.read_result(frame)),
            "agent_start" => events.extend(self.begin_turn()),
            // The agent goes on by itself, for example to retry.
            "agent_end" if frame["yielded"] == false => {}
            "agent_end" => events.extend(self.end_turn()),
            "message_end" => self.read_message(&frame["message"]),
            "message_update" => events.extend(read_update(&frame["assistantMessageEvent"])),
            "auto_retry_start" => events.push(Event::AgentRetry {
                delay_ms: frame["delayMs"].as_u64().unwrap_or_default(),
                usage: is_usage_problem(None, text_of(&frame["errorMessage"])),
            }),
            "host_tool_call" => events.push(self.read_call(frame)),
            "host_tool_cancel" => self
                .calls
                .retain(|_, waiting| frame["targetId"] != **waiting),
            _ => {}
        }

        events
    }

    /// A new session abandons a turn without a word.
    pub fn end_turn(&mut self) -> Option<Event> {
        let Turn { text, error } = self.turn.take()?;
        Some(Event::TurnEnded { text, error })
    }

    fn begin_turn(&mut self) -> Option<Event> {
        // After a retry the same turn starts again.
        if self.turn.is_some() {
            return None;
        }
        self.turn = Some(Turn::default());
        Some(Event::TurnStarted)
    }

    /// Whether NeoPi takes a prompt. Once it has, only the result counts: a later failure is
    /// reported here as well, but with less detail.
    fn read_response(&mut self, frame: &Value, events: &mut Vec<Event>) {
        let Some(prompt) = find_prompt(frame).filter(|prompt| self.sent.remove(prompt)) else {
            return;
        };

        if frame["success"] != true {
            let problem = name_problem(None, text_of(&frame["error"]), false);
            events.push(Event::PromptRefused { prompt, problem });
            return;
        }

        events.push(Event::PromptAccepted { prompt });
        match frame["data"]["agentInvoked"] == false {
            // Done already; no result follows.
            true => events.push(Event::PromptDone {
                prompt,
                error: None,
                aborted: false,
            }),
            false => {
                self.accepted.insert(prompt);
            }
        }
    }

    fn read_result(&mut self, frame: &Value) -> Option<Event> {
        let prompt = find_prompt(frame).filter(|prompt| self.accepted.remove(prompt))?;
        let status = text_of(&frame["status"]);
        Some(Event::PromptDone {
            prompt,
            error: (status == "error").then(|| name_prompt_problem(&frame["error"])),
            aborted: status == "aborted",
        })
    }

    fn read_message(&mut self, message: &Value) {
        let Some(turn) = self
            .turn
            .as_mut()
            .filter(|_| message["role"] == "assistant")
        else {
            return;
        };

        let blocks = message["content"].as_array().into_iter().flatten();
        turn.text = blocks
            .filter(|block| block["type"] == "text")
            .map(|block| text_of(&block["text"]))
            .collect();

        turn.error = (message["stopReason"] == "error").then(|| {
            let words = text_of(&message["errorMessage"]);
            name_problem(message["errorStatus"].as_u64(), words, false)
        });
    }

    fn read_call(&mut self, frame: &Value) -> Event {
        let call = CallId(text_of(&frame["toolCallId"]).to_owned());
        self.calls
            .insert(call.clone(), text_of(&frame["id"]).to_owned());
        Event::ToolCall {
            call,
            tool: read_call(text_of(&frame["toolName"]), &frame["arguments"]),
        }
    }
}

/// A finished `report` is news before NeoPi runs it.
fn read_update(update: &Value) -> Option<Event> {
    let call = &update["toolCall"];
    if update["type"] != "toolcall_end" || call["name"] != "report" {
        return None;
    }

    match read_call("report", &call["arguments"]) {
        Tool::Report(report) => Some(Event::ReportSeen {
            call: CallId(text_of(&call["id"]).to_owned()),
            report,
        }),
        // It is explained to the assistant when NeoPi runs it.
        _ => None,
    }
}
