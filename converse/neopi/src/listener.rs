//! Turns NeoPi's frames into events. It only reads: it has no clock and sends nothing.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gruve_events::{CallId, Event, Problem, PromptId, Tool};
use gruve_orders::read_call;
use serde_json::Value;
use tokio::time::Instant;

use crate::problems::{is_usage_problem, name_message_problem, name_problem, name_prompt_problem};

/// The events that are read here. NeoPi sends no others.
pub const WANTED_EVENTS: [&str; 10] = [
    "agent_start",
    "agent_end",
    "message_update",
    "message_end",
    "tool_execution_start",
    "tool_execution_end",
    "auto_retry_start",
    "auto_retry_end",
    "retry_fallback_applied",
    "notice",
];

const BETWEEN_SIGNS_OF_LIFE: Duration = Duration::from_secs(1);

/// What the assistant did, and the number of the event that asked for it, if one did.
#[derive(Clone, Debug, PartialEq)]
pub struct Heard {
    pub event: Event,
    pub cause: Option<u64>,
}

/// The name of a command on the wire. NeoPi repeats it in every answer, so the answer itself
/// tells its cause.
pub fn name_command(kind: &str, cause: u64) -> String {
    format!("{kind}-{cause}")
}

pub fn name_prompt(prompt: PromptId, cause: u64) -> String {
    name_command(&format!("prompt-{}", prompt.0), cause)
}

/// The kind of command that a frame answers, and the cause of that command.
pub fn find_command(frame: &Value) -> Option<(&str, u64)> {
    let (kind, cause) = frame["id"].as_str()?.rsplit_once('-')?;
    Some((kind, cause.parse().ok()?))
}

fn find_prompt(frame: &Value) -> Option<PromptId> {
    let (kind, _) = find_command(frame)?;
    kind.strip_prefix("prompt-")?.parse().ok().map(PromptId)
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
    /// NeoPi has a spending limit of its own. A turn that reaches it looks as if somebody had
    /// stopped it, and only a notice tells the difference.
    is_over_cost_cap: bool,
}

#[derive(Default)]
pub struct Listener {
    /// NeoPi's run goes on without a turn, until a job wakes it.
    awaiting_jobs: bool,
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

    pub fn read(&mut self, frame: &Value, now: Instant) -> Vec<Heard> {
        let sign_of_life = self.find_sign_of_life(frame, now);
        let cause = find_command(frame).map(|(_, cause)| cause);
        let events = self.read_events(frame);

        let events = events.into_iter().map(|event| Heard { event, cause });
        sign_of_life.into_iter().chain(events).collect()
    }

    /// Every frame is a sign of life, but one a second is enough. The answer to a probe always
    /// counts, because somebody waits for it.
    fn find_sign_of_life(&mut self, frame: &Value, now: Instant) -> Option<Heard> {
        let probe = find_command(frame).filter(|(kind, _)| *kind == "probe");
        let is_due = self
            .last_sign_of_life
            .is_none_or(|last| now - last >= BETWEEN_SIGNS_OF_LIFE);
        if probe.is_none() && !is_due {
            return None;
        }

        self.last_sign_of_life = Some(now);
        Some(Heard {
            event: Event::AgentAlive,
            cause: probe.map(|(_, cause)| cause),
        })
    }

    fn read_events(&mut self, frame: &Value) -> Vec<Event> {
        let mut events = vec![];

        match text_of(&frame["type"]) {
            "response" => self.read_response(frame, &mut events),
            "prompt_result" => events.extend(self.read_result(frame)),
            "agent_start" => events.extend(self.begin_turn()),
            // The agent goes on by itself, for example to retry.
            "agent_end" if frame["yielded"] == false => {}
            "agent_end" => {
                self.read_judgement(&frame["messages"]);
                // Work that is still awaited is told again after every turn. GRUVE forgets it when
                // it stops a turn or opens a new session, and NeoPi can do both without a frame.
                let pending = frame["awaitingAsyncWork"] == true;
                if pending || self.awaiting_jobs {
                    events.push(Event::AgentBackground { pending });
                }
                self.awaiting_jobs = pending;
                events.extend(self.end_turn());
            }
            "session_settled" if self.awaiting_jobs => {
                self.awaiting_jobs = false;
                events.push(Event::AgentBackground { pending: false });
            }
            "message_end" => self.read_message(&frame["message"]),
            "message_update" => events.extend(read_update(&frame["assistantMessageEvent"])),
            "notice" => self.read_notice(frame),
            "auto_retry_start" => events.push(self.read_retry(frame)),
            "tool_execution_start" | "tool_execution_end" if frame["toolName"] == "bash" => {
                if let Some(id) = frame["toolCallId"].as_str().filter(|id| !id.is_empty()) {
                    let call = CallId(id.to_owned());
                    events.push(if frame["type"] == "tool_execution_start" {
                        Event::ShellStarted { call }
                    } else {
                        Event::ShellEnded { call }
                    });
                }
            }
            "host_tool_call" => events.push(self.read_tool_call(frame)),
            "host_tool_cancel" => self
                .calls
                .retain(|_, waiting| frame["targetId"] != **waiting),
            _ => {}
        }

        events
    }

    /// A new session abandons a turn without a word.
    pub fn end_turn(&mut self) -> Option<Event> {
        let turn = self.turn.take()?;
        let error = match turn.is_over_cost_cap {
            true => Some(Problem::Usage),
            false => turn.error,
        };
        Some(Event::TurnEnded {
            text: turn.text,
            error,
        })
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

        turn.error = name_message_problem(message);
    }

    /// NeoPi judges some failures only after their message has ended. It then repeats the message,
    /// with its judgement, at the end of the turn. The prompt's result comes from there as well.
    /// The text does not: where NeoPi hides secrets from the model, they are still hidden there.
    fn read_judgement(&mut self, messages: &Value) {
        let mut messages = messages.as_array().into_iter().flatten();
        let last = messages.rfind(|message| message["role"] == "assistant");
        if let (Some(turn), Some(message)) = (&mut self.turn, last) {
            turn.error = name_message_problem(message);
        }
    }

    /// The same source also warns before the limit is reached.
    fn read_notice(&mut self, frame: &Value) {
        if let Some(turn) = &mut self.turn
            && frame["source"] == "cost-gate"
            && frame["level"] == "error"
        {
            turn.is_over_cost_cap = true;
        }
    }

    /// NeoPi will send the request again after a delay.
    fn read_retry(&self, frame: &Value) -> Event {
        // NeoPi varies the delay at random, so it is rarely a whole number.
        let delay_ms = frame["delayMs"].as_f64().unwrap_or_default().ceil() as u64;
        let failed_for_usage = match self.turn.as_ref().and_then(|turn| turn.error) {
            // The failed message told its status, which the retry does not.
            Some(problem) => problem == Problem::Usage,
            None => is_usage_problem(None, text_of(&frame["errorMessage"])),
        };

        Event::AgentRetry {
            delay_ms,
            // Without a delay NeoPi goes on at once, for example with another account or model.
            usage: failed_for_usage && delay_ms > 0,
        }
    }

    fn read_tool_call(&mut self, frame: &Value) -> Event {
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
