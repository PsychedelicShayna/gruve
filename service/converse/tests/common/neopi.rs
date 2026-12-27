//! A NeoPi that follows a script. It speaks the real protocol over a pipe in memory, so the
//! client under test is the real one.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gruve_converse::Launcher;
use gruve_neopi::{Assistant, NeoPi};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines, duplex};
use tokio::time::{Instant, sleep, sleep_until, timeout};

/// More than any usual command.
const PIPE_SIZE: usize = 1 << 20;
/// A model needs a moment for everything, and so does the end of a turn.
const PACE: Duration = Duration::from_secs(1);

/// What NeoPi does during a turn, one after the other.
#[derive(Clone, Debug)]
pub enum Act {
    Report(&'static str, &'static str),
    Bash(fn(&str) -> String),
    Speak(&'static str),
    Delegate(&'static str),
    /// Gives away exact steps, written as the tool takes them, and a task that can be empty.
    GiveSteps(&'static str, &'static str),
    /// The provider refuses, with this status and message.
    Fail(u64, &'static str),
    /// The connection to the provider is lost. Only the result of the prompt says so clearly. If
    /// another prompt has arrived meanwhile, it is accepted before that result.
    LoseConnection,
    /// Nothing more happens until somebody stops it.
    Stall,
    /// The program hangs. It reads nothing more, but its pipes stay open.
    Hang,
    /// It closes the pipe for commands, and goes on otherwise.
    StopListening,
    /// The program ends.
    Die,
}

/// What NeoPi does with a prompt.
#[derive(Clone, Debug)]
pub enum Reply {
    Turn(Vec<Act>),
    /// It takes this long to refuse the prompt.
    Refuse(Duration, &'static str),
    /// It accepts the prompt and has nothing to do for it.
    Nothing,
    /// It takes this long to accept the prompt.
    Late(Duration, Vec<Act>),
}

/// What the test and every started program share.
#[derive(Default)]
pub struct Script {
    pub replies: VecDeque<Reply>,
    /// Every prompt that arrived.
    pub prompts: Vec<String>,
    /// What the tool calls returned.
    pub answers: Vec<String>,
    pub bash: Vec<String>,
    pub programs: usize,
    pub fresh_conversations: usize,
    /// Told to stop, it says yes and goes on.
    pub ignores_stops: bool,
    /// The next program that is asked for a fresh conversation ends after this long instead.
    pub dies_opening: Option<Duration>,
}

pub type Shared = Arc<Mutex<Script>>;

struct Turn {
    /// The name of its prompt.
    prompt: Value,
    acts: VecDeque<Act>,
}

struct Later {
    at: Instant,
    turn: Turn,
    is_accepted: bool,
}

struct Program {
    script: Shared,
    commands: Lines<BufReader<DuplexStream>>,
    frames: DuplexStream,
    turn: Option<Turn>,
    late: Option<Later>,
    calls: usize,
    /// The tools that were handed over.
    tools: Value,
}

impl Program {
    async fn say(&mut self, frame: Value) {
        // Whoever listened may have replaced this program.
        let _ = self.frames.write_all(format!("{frame}\n").as_bytes()).await;
    }

    async fn grant(&mut self, command: &Value, data: Value) {
        self.say(json!({
            "id": command["id"], "type": "response", "command": command["type"],
            "success": true, "data": data,
        }))
        .await;
    }

    async fn call(&mut self, tool: &str, arguments: Value) {
        self.calls += 1;
        let call = format!("call_{}", self.calls);
        let update = json!({"type": "toolcall_end", "toolCall": {
            "type": "toolCall", "id": call, "name": tool, "arguments": arguments,
        }});
        self.say(json!({"type": "message_update", "assistantMessageEvent": update}))
            .await;
        self.say(json!({
            "type": "host_tool_call", "id": format!("host_{}", self.calls),
            "toolCallId": call, "toolName": tool, "arguments": arguments,
        }))
        .await;
    }

    async fn say_result(&mut self, prompt: &Value, status: &str, error: Value) {
        self.say(json!({
            "type": "prompt_result", "id": prompt, "agentInvoked": true,
            "status": status, "error": error, "sessionSettled": true,
        }))
        .await;
    }

    async fn end_turn(&mut self, status: &str, error: Value) {
        let Some(turn) = self.turn.take() else { return };
        self.say(json!({"type": "agent_end", "messages": [], "yielded": true}))
            .await;
        self.say_result(&turn.prompt, status, error).await;
    }

    async fn lose_connection(&mut self) {
        let Some(turn) = self.turn.take() else { return };
        let words = "Connection error.";
        self.say_message("error", "", json!({"message": words}))
            .await;
        self.say(json!({"type": "agent_end", "messages": [], "yielded": true}))
            .await;

        let waiting = timeout(Duration::from_millis(1), self.commands.next_line()).await;
        if let Ok(Ok(Some(line))) = waiting {
            let command: Value = serde_json::from_str(&line).unwrap();
            let reply = {
                let mut script = self.script.lock().unwrap();
                script.prompts.push(command["message"].to_string());
                script.replies.pop_front()
            };
            match reply {
                Some(Reply::Turn(acts)) => {
                    self.grant(&command, json!({})).await;
                    let turn = Turn {
                        prompt: command["id"].clone(),
                        acts: acts.into(),
                    };
                    self.late = Some(Later {
                        at: Instant::now(),
                        turn,
                        is_accepted: true,
                    });
                }
                Some(Reply::Nothing) => {
                    self.grant(&command, json!({"agentInvoked": false})).await;
                }
                other => panic!("{other:?} cannot follow a lost connection"),
            }
        }
        self.say_result(
            &turn.prompt,
            "error",
            json!({"message": words, "retryable": true}),
        )
        .await;
    }

    async fn say_message(&mut self, stop_reason: &str, text: &str, error: Value) {
        self.say(json!({"type": "message_end", "message": {
            "role": "assistant", "stopReason": stop_reason,
            "content": [{"type": "text", "text": text}],
            "errorMessage": error["message"], "errorStatus": error["httpStatus"],
        }}))
        .await;
    }

    /// The next act. Returns whether the program goes on living.
    async fn act(&mut self) -> bool {
        sleep(PACE).await;
        loop {
            let Some(turn) = &mut self.turn else {
                return true;
            };
            match turn.acts.pop_front() {
                Some(Act::Bash(choose)) => {
                    // Native calls stay inside NeoPi, not on the host_tool_call channel.
                    let command = {
                        let mut script = self.script.lock().unwrap();
                        let command = choose(script.prompts.last().unwrap());
                        script.bash.push(command.clone());
                        command
                    };
                    self.say(json!({
                        "type": "tool_execution_start", "toolCallId": "native", "toolName": "bash",
                        "args": {"command": command},
                    }))
                    .await;
                    self.say(json!({
                    "type": "tool_execution_end", "toolCallId": "native", "toolName": "bash",
                    "isError": false, "result": {"content": [{"type": "text", "text": "[{\"success\":true}]"}]},
                })).await;
                    continue;
                }
                Some(Act::Report(state, note)) => {
                    self.call("report", json!({"state": state, "note": note}))
                        .await;
                }
                Some(Act::Speak(text)) => {
                    self.call("speak", json!({"text": text, "purpose": "answer"}))
                        .await;
                }
                Some(Act::Delegate(task)) => {
                    self.call("delegate", json!({"task": task, "kind": "scout"}))
                        .await;
                }
                Some(Act::GiveSteps(steps, task)) => {
                    let steps: Value = serde_json::from_str(steps).unwrap();
                    let kind = if task.is_empty() { "hands" } else { "scout" };
                    let arguments = json!({"kind": kind, "task": task, "steps": steps});
                    self.call("delegate", arguments).await;
                }
                Some(Act::Fail(status, message)) => {
                    let error =
                        json!({"message": message, "httpStatus": status, "retryable": false});
                    self.say_message("error", "", error.clone()).await;
                    self.end_turn("error", error).await;
                }
                Some(Act::LoseConnection) => self.lose_connection().await,
                Some(Act::Stall) => {}
                Some(Act::Hang) => std::future::pending().await,
                Some(Act::StopListening) => {
                    let (closed, _) = duplex(1);
                    self.commands = BufReader::new(closed).lines();
                    std::future::pending().await
                }
                Some(Act::Die) => return false,
                None => {
                    self.say_message("stop", "That is all.", Value::Null).await;
                    self.end_turn("completed", Value::Null).await;
                }
            }
            return true;
        }
    }

    async fn begin(&mut self, turn: Turn, is_accepted: bool) -> bool {
        if !is_accepted {
            self.say(json!({
                "id": turn.prompt, "type": "response", "command": "prompt",
                "success": true, "data": {},
            }))
            .await;
        }
        self.say(json!({"type": "agent_start"})).await;
        self.turn = Some(turn);
        self.act().await
    }

    async fn take_prompt(&mut self, command: &Value) -> bool {
        let reply = {
            let mut script = self.script.lock().unwrap();
            let message = command["message"].as_str().unwrap().to_owned();
            script.prompts.push(message);
            script.replies.pop_front().expect("a prompt too many")
        };
        let prompt = command["id"].clone();
        let turn = |acts: Vec<Act>| Turn {
            prompt: prompt.clone(),
            acts: acts.into(),
        };

        match reply {
            Reply::Turn(acts) => return self.begin(turn(acts), false).await,
            Reply::Nothing => self.grant(command, json!({"agentInvoked": false})).await,
            Reply::Late(after, acts) => {
                self.late = Some(Later {
                    at: Instant::now() + after,
                    turn: turn(acts),
                    is_accepted: false,
                });
            }
            Reply::Refuse(after, error) => {
                sleep(after).await;
                self.say(json!({
                    "id": prompt, "type": "response", "command": "prompt",
                    "success": false, "error": error,
                }))
                .await;
            }
        }
        true
    }

    /// Returns whether the program goes on living.
    async fn obey(&mut self, command: &Value) -> bool {
        match command["type"].as_str().unwrap() {
            "prompt" => return self.take_prompt(command).await,
            "host_tool_result" => {
                let answer = command["result"]["content"][0]["text"].as_str().unwrap();
                self.script.lock().unwrap().answers.push(answer.to_owned());
                return self.act().await;
            }
            "abort_and_restore_queue" => {
                sleep(PACE).await;
                if !self.script.lock().unwrap().ignores_stops {
                    self.end_turn("aborted", Value::Null).await;
                }
                self.grant(command, json!({"steering": [], "followUp": []}))
                    .await;
            }
            "new_session" => {
                let dies_after = self.script.lock().unwrap().dies_opening.take();
                if let Some(dies_after) = dies_after {
                    sleep(dies_after).await;
                    return false;
                }
                self.script.lock().unwrap().fresh_conversations += 1;
                self.grant(command, json!({"cancelled": false})).await;
            }
            "set_host_tools" => {
                self.tools = command["tools"].clone();
                self.tools
                    .as_array_mut()
                    .unwrap()
                    .extend([json!({"name":"bash"}), json!({"name":"read"})]);
                self.grant(command, json!({})).await;
            }
            "get_state" => {
                let state = json!({"dumpTools": self.tools});
                self.grant(command, state).await;
            }
            _ => self.grant(command, json!({})).await,
        }
        true
    }

    async fn run(mut self) {
        let ready = json!({"type": "ready", "capabilities": ["abort_and_restore_queue"]});
        self.say(ready).await;

        loop {
            let late = self.late.as_ref().map(|later| later.at);
            let lives_on = tokio::select! {
                line = self.commands.next_line() => {
                    let Ok(Some(line)) = line else { return };
                    self.obey(&serde_json::from_str(&line).unwrap()).await
                }
                () = async { sleep_until(late.unwrap()).await }, if late.is_some() => {
                    let later = self.late.take().unwrap();
                    self.begin(later.turn, later.is_accepted).await
                }
            };
            if !lives_on {
                return;
            }
        }
    }
}

fn start_program(script: Shared) -> NeoPi {
    script.lock().unwrap().programs += 1;
    let (input, commands) = duplex(PIPE_SIZE);
    let (frames, output) = duplex(PIPE_SIZE);
    let program = Program {
        script,
        commands: BufReader::new(commands).lines(),
        frames,
        turn: None,
        late: None,
        calls: 0,
        tools: json!([]),
    };
    tokio::spawn(program.run());
    NeoPi::over(BufReader::new(output), input)
}

/// Starts the scripted program each time the service asks for one.
pub fn launcher(script: Shared) -> Launcher {
    Box::new(move |cause| {
        let neopi = start_program(script.clone());
        Box::pin(async move { Assistant::start(neopi, None, cause).await })
    })
}
