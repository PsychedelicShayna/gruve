//! NeoPi as a subprocess, spoken to over its RPC protocol: one JSON object per line in each direction.
//!
//! The protocol is described in NeoPi's `docs/rpc.md`. OMP speaks the same one and is the fallback.

use std::path::{Path, PathBuf};
use std::pin::{Pin, pin};
use std::process::Stdio;

use anyhow::{Context, anyhow, bail};
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

use super::tools::{Reply, ToolSpec};

/// Programs to look for, best first.
const PROGRAMS: &[&str] = &["npi-nightly", "npi", "neopi", "omp"];

/// How to start the assistant.
#[derive(Clone, Debug)]
pub struct Launch {
    pub program: PathBuf,
    pub model: Option<String>,
    pub thinking: String,
    pub instructions: String,
}

impl Launch {
    /// The first known program on the search path.
    pub fn find_program() -> Option<PathBuf> {
        let path = std::env::var_os("PATH")?;
        PROGRAMS.iter().find_map(|name| std::env::split_paths(&path).map(|dir| dir.join(name)).find(|p| p.is_file()))
    }

    fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        // The canvas gives the assistant its only tools and its whole context. Nothing of the coding agent is needed.
        command.args(["--mode", "rpc", "--no-session", "--no-title", "--no-tools", "--no-lsp"]);
        command.args(["--no-extensions", "--no-skills", "--no-rules", "--no-context-files"]);
        if self.program.file_name() != Some(Path::new("omp").as_os_str()) {
            // OMP does not have these. It still ends when its input closes.
            command.args(["--no-mcp", "--exit-with-parent"]);
        }
        // Settings of the person's own can switch on tools that `--no-tools` leaves in: learning and memory. These are
        // laid over them. `greet` does not rely on it.
        let overlay = std::env::temp_dir().join(format!("gruve-canvas-assistant-{}.yml", std::process::id()));
        if std::fs::write(&overlay, OVERLAY).is_ok() {
            command.arg("--config").arg(overlay);
        }
        command.args(["--thinking", &self.thinking, "--system-prompt", &self.instructions]);
        if let Some(model) = &self.model {
            command.args(["--model", model]);
        }
        // Away from any project, whose settings would otherwise apply.
        command.current_dir(std::env::temp_dir());
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).kill_on_drop(true);
        command
    }
}

const OVERLAY: &str = "autolearn:\n  enabled: false\nmemory:\n  backend: \"off\"\n";

/// What the assistant does. A block is one piece of text or one call within its answer.
#[derive(Debug, PartialEq)]
pub enum Event {
    Say {
        block: String,
        delta: String,
    },
    /// A piece of text is complete. This is all of it, whatever the pieces were.
    Said {
        block: String,
        text: String,
    },
    CallBegins {
        block: String,
        call: String,
        tool: String,
    },
    CallGrows {
        block: String,
        delta: String,
    },
    /// A complete call, which waits for an answer.
    Call {
        id: String,
        /// The name the assistant gave it when it began to write it.
        call: String,
        tool: String,
        arguments: Value,
    },
    /// It no longer waits for the answer to this call.
    Cancel {
        id: String,
    },
    /// Words of the person have reached the assistant. If it was busy, that takes until its next message.
    Heard,
    /// The assistant finished with a prompt, or with words from a live conversation. Those have no number.
    Answered {
        prompt: Option<u64>,
        problem: Option<String>,
        /// It was broken off, perhaps before it began.
        dropped: bool,
    },
    /// It has done what it was told to stop. Whatever it says from here on belongs to later words.
    Stopped,
    /// Words from a live conversation have reached the assistant. `begins` unless it is already busy with such words. Then
    /// one `Answered` follows for all of them.
    Spoken {
        text: String,
        begins: bool,
    },
    Live(Live),
}

/// What happens in a live conversation. The person has it with a voice of its own, which hands to the assistant what it
/// cannot do itself.
#[derive(Debug, PartialEq)]
pub enum Live {
    /// The other end took the call, or why not.
    Answer { call: u64, sdp: Result<String, String> },
    /// What the person or the voice has said so far in one turn.
    Transcript { person: bool, turn: u64, text: String, done: bool },
    /// The other end is gone.
    Ends { problem: Option<String> },
    /// After `hang_up`: there can be another call now.
    Free,
}

pub struct NeoPi {
    output: Lines<Pin<Box<dyn AsyncBufRead + Send>>>,
    input: mpsc::UnboundedSender<String>,
    /// Writes what is put in there. It ends when this is dropped, even if nobody reads any more, and by itself only when
    /// it can write no more.
    writer: JoinSet<()>,
    /// The prompts that are not answered yet.
    open: Vec<u64>,
    calls: u64,
    /// How often it was told to stop and has not said yet that it did.
    stops: usize,
    /// It is busy with words from a live conversation. These are no prompts.
    spoken: bool,
    /// Its last message was a complete answer. Words that reach it now are not part of what it answered.
    finished: bool,
    /// What else the last frame meant.
    then: Option<Event>,
    /// Ends the process when dropped.
    _child: Option<Child>,
}

impl NeoPi {
    pub fn launch(launch: &Launch) -> anyhow::Result<Self> {
        let mut child = launch.command().spawn().with_context(|| format!("starting {}", launch.program.display()))?;
        let output = child.stdout.take().context("no output")?;
        let input = child.stdin.take().context("no input")?;
        Ok(Self { _child: Some(child), ..Self::over(BufReader::new(output), input) })
    }

    pub fn over(output: impl AsyncBufRead + Send + 'static, input: impl AsyncWrite + Send + 'static) -> Self {
        let output: Pin<Box<dyn AsyncBufRead + Send>> = Box::pin(output);
        let (lines, mut waiting) = mpsc::unbounded_channel::<String>();
        let mut writer = JoinSet::new();
        writer.spawn(async move {
            let mut input = pin!(input);
            while let Some(line) = waiting.recv().await {
                if input.write_all(line.as_bytes()).await.is_err() || input.flush().await.is_err() {
                    return;
                }
            }
        });
        Self {
            output: output.lines(),
            input: lines,
            writer,
            open: vec![],
            calls: 0,
            stops: 0,
            spoken: false,
            finished: false,
            then: None,
            _child: None,
        }
    }

    /// Waits until the assistant is ready, then hands it the tools.
    ///
    /// It must have no tool besides those it is handed here: a call to any other would be carried out by the assistant
    /// itself, where nothing asks whether it may. Its settings can switch such tools on whatever it was started with, so
    /// it is asked what it has, and an answer that does not say, or says it in a way that is not understood, counts as
    /// a no.
    pub async fn greet(&mut self, tools: &[&ToolSpec]) -> anyhow::Result<()> {
        while self.read().await?["type"] != "ready" {}
        self.request(host_tools(tools)).await?;
        let state = self.request(json!({"id": "state", "type": "get_state", "includeDump": true})).await?;
        let Some(has) = state["dumpTools"].as_array() else {
            bail!("it does not say which tools it has, so it cannot be trusted with the canvas");
        };
        let unclear = "it names its tools in a way the canvas does not understand, so it cannot be trusted with it";
        let names =
            has.iter().map(|tool| tool.as_object().and_then(|tool| tool.get("name")?.as_str()).context(unclear));
        let names = names.collect::<anyhow::Result<Vec<_>>>()?;
        let own: Vec<_> = names.into_iter().filter(|name| tools.iter().all(|tool| tool.name != *name)).collect();
        if !own.is_empty() {
            bail!(
                "it has tools of its own that the canvas cannot refuse ({}). Switch them off in its settings",
                own.join(", ")
            );
        }
        let events = json!({"id": "events", "type": "set_event_filter", "events": ["message_start", "message_update", "turn_end", "agent_end"], "messageUpdates": "delta"});
        self.request(events).await.map(drop)
    }

    /// Replaces the tools it has, from its next request on. Calls to one that is gone are cancelled.
    pub fn offer(&mut self, tools: &[&ToolSpec]) -> anyhow::Result<()> {
        self.write(&host_tools(tools))
    }

    /// Sends a command and waits for its response. Returns what that holds. Only for the time before the first prompt.
    async fn request(&mut self, command: Value) -> anyhow::Result<Value> {
        self.write(&command)?;
        loop {
            let mut frame = self.read().await?;
            if frame["type"] == "response" && frame["id"] == command["id"] {
                if frame["success"] == true {
                    return Ok(frame["data"].take());
                }
                bail!("{} was refused: {}", command["type"], frame["error"]);
            }
        }
    }

    /// `prompt` is a number that no other prompt has.
    pub fn prompt(&mut self, prompt: u64, message: String) -> anyhow::Result<()> {
        self.open.push(prompt);
        // If the assistant is busy, the words reach it at the next opportunity instead of after everything else.
        self.write(&json!({"id": format!("{PROMPT}{prompt}"), "type": "prompt", "message": message, "streamingBehavior": "steer"}))
    }

    /// Ends the answer, together with words that still wait for their turn. A plain `abort` would go on with those.
    pub fn stop(&mut self) -> anyhow::Result<()> {
        self.stops += 1;
        self.write(&json!({"id": STOP, "type": "abort_and_restore_queue"}))
    }

    /// Begins a live conversation with the viewport whose offer this is. Returns the number of the call.
    pub fn call(&mut self, offer: &str) -> anyhow::Result<u64> {
        self.calls += 1;
        self.write(&json!({"id": format!("{CALL}{}", self.calls), "type": "live_connect", "sdpOffer": offer}))?;
        Ok(self.calls)
    }

    /// Ends the live conversation. It also has to be told when that ended by itself, to know when the next can begin.
    pub fn hang_up(&mut self) -> anyhow::Result<()> {
        self.write(&json!({"id": HANG_UP, "type": "live_stop"}))
    }

    pub fn answer(&mut self, call: String, result: Result<Reply, String>) -> anyhow::Result<()> {
        let is_error = result.is_err();
        let Reply { text, pictures } = result.unwrap_or_else(Reply::from);
        let mut content = vec![json!({"type": "text", "text": text})];
        content.extend(pictures.iter().map(|p| json!({"type": "image", "data": p.base64, "mimeType": p.mime})));
        let result = json!({"content": content});
        self.write(&json!({"type": "host_tool_result", "id": call, "result": result, "isError": is_error}))
    }

    /// Whether it is busy with words from a live conversation.
    pub fn answers_live(&self) -> bool {
        self.spoken
    }

    /// The next thing the assistant does, or `None` once it is gone.
    pub async fn next(&mut self) -> Option<Event> {
        if let Some(event) = self.then.take() {
            return Some(event);
        }
        loop {
            // Dropped halfway by `select!`, this loses nothing: the reader keeps an unfinished line.
            let frame = self.read().await.ok()?;
            if let Some(event) = live(&frame) {
                return Some(Event::Live(event));
            } else if frame["type"] == "response" && frame["id"] == STOP {
                self.stops = self.stops.saturating_sub(1);
                if self.stops == 0 && frame["success"] == true {
                    return Some(Event::Stopped);
                }
            } else if frame["type"] == "turn_end" {
                self.finished = frame["message"]["stopReason"] == "stop";
            } else if let Some(text) = spoken(&frame) {
                self.finished = false;
                return Some(Event::Spoken { text, begins: !std::mem::replace(&mut self.spoken, true) });
            } else if let Some(problem) = end(&frame) {
                if std::mem::take(&mut self.spoken) {
                    return Some(Event::Answered { prompt: None, problem, dropped: false });
                }
            } else if let Some(problem) = outcome(&frame) {
                // One that fails early can be reported in both ways, and counts once.
                let prompt = frame["id"].as_str().and_then(|id| id.strip_prefix(PROMPT)?.parse().ok());
                if let Some(i) = self.open.iter().position(|open| Some(*open) == prompt) {
                    self.open.remove(i);
                    return Some(Event::Answered { prompt, problem, dropped: frame["status"] == "aborted" });
                }
            } else if let Some(event) = understand(&frame) {
                // It can go on with typed words right away, without a word about having answered the live ones.
                if matches!(event, Event::Heard)
                    && std::mem::take(&mut self.finished)
                    && std::mem::take(&mut self.spoken)
                {
                    self.then = Some(event);
                    return Some(Event::Answered { prompt: None, problem: None, dropped: false });
                }
                return Some(event);
            }
        }
    }

    async fn read(&mut self) -> anyhow::Result<Value> {
        loop {
            let line = tokio::select! {
                biased;
                line = self.output.next_line() => line?.ok_or_else(|| anyhow!("it ended"))?,
                // Without this, words would be waiting for an answer that never comes.
                Some(_) = self.writer.join_next() => bail!("it takes no more input"),
            };
            // Anything that is not JSON is stray output of some library.
            if let Ok(frame) = serde_json::from_str(&line) {
                return Ok(frame);
            }
        }
    }

    /// Never waits, because an assistant that is slow to read must not keep the person from stopping it.
    fn write(&self, command: &Value) -> anyhow::Result<()> {
        self.input.send(format!("{command}\n")).map_err(|_| anyhow!("it takes no more input"))
    }
}

/// The command that gives it these tools and no others.
fn host_tools(tools: &[&ToolSpec]) -> Value {
    // `essential` keeps a tool in every request; others may have to be discovered first.
    let tool = |t: &&ToolSpec| json!({"name": t.name, "label": t.name, "description": t.description, "parameters": t.parameters, "loadMode": "essential"});
    json!({"id": TOOLS, "type": "set_host_tools", "tools": tools.iter().map(tool).collect::<Vec<_>>()})
}

const TOOLS: &str = "tools";
const PROMPT: &str = "prompt-";
const CALL: &str = "live-";
const HANG_UP: &str = "hang-up";
const STOP: &str = "stop";

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn live(frame: &Value) -> Option<Live> {
    Some(match frame["type"].as_str()? {
        "response" if frame["id"] == HANG_UP => Live::Free,
        "response" => {
            let call = frame["id"].as_str()?.strip_prefix(CALL)?.parse().ok()?;
            let sdp = frame["data"]["sdpAnswer"].as_str().filter(|_| frame["success"] == true);
            let problem = || frame["error"].as_str().unwrap_or("There was no answer.").to_owned();
            Live::Answer { call, sdp: sdp.map(str::to_owned).ok_or_else(problem) }
        }
        "live_transcript" => Live::Transcript {
            person: frame["role"] == "user",
            turn: frame["turn"].as_u64()?,
            text: text(&frame["text"]),
            done: frame["final"] == true,
        },
        "live_end" => Live::Ends { problem: frame["error"].as_str().map(str::to_owned) },
        _ => return None,
    })
}

/// The words of the person that a live conversation hands to the assistant. Empty if it only has something to say itself.
fn spoken(frame: &Value) -> Option<String> {
    let message = &frame["message"];
    if frame["type"] != "message_start" || message["customType"] != "live-delegation" {
        return None;
    }
    let content = match &message["content"] {
        Value::Array(parts) => parts.iter().map(|part| text(&part["text"])).collect(),
        content => text(content),
    };
    let input = content.split_once("<input>").and_then(|(_, rest)| rest.split_once("</input>"));
    let plain = |(input, _): (&str, &str)| input.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&");
    Some(input.map(plain).unwrap_or_default())
}

/// Whether the assistant is done with everything it was busy with, and with what problem.
fn end(frame: &Value) -> Option<Option<String>> {
    let goes_on = || if frame["yielded"].is_null() { frame["isTerminal"] == false } else { frame["yielded"] == false };
    if frame["type"] != "agent_end" || goes_on() {
        return None;
    }
    let last = frame["messages"].as_array().and_then(|messages| messages.last());
    let failed = last.filter(|last| last["stopReason"] == "error");
    Some(failed.map(|last| last["errorMessage"].as_str().unwrap_or("The assistant failed.").to_owned()))
}

/// Whether this ends a prompt, and with what problem. Usually a `prompt_result` does, but one that is not even accepted
/// only gets a response.
fn outcome(frame: &Value) -> Option<Option<String>> {
    let (failed, message) = match frame["type"].as_str()? {
        "prompt_result" => (frame["status"] == "error", &frame["error"]["message"]),
        "response" if frame["success"] == false => (true, &frame["error"]),
        "response" if frame["data"]["agentInvoked"] == false => (false, &Value::Null),
        _ => return None,
    };
    Some(failed.then(|| message.as_str().unwrap_or("The assistant failed.").to_owned()))
}

fn understand(frame: &Value) -> Option<Event> {
    match frame["type"].as_str()? {
        "message_start" => (frame["message"]["role"] == "user").then_some(Event::Heard),
        "message_update" => {
            let update = &frame["assistantMessageEvent"];
            let block = format!("{}:{}", text(&frame["messageId"]), update["contentIndex"]);
            Some(match update["type"].as_str()? {
                "text_delta" => Event::Say { block, delta: text(&update["delta"]) },
                "text_end" => Event::Said { block, text: text(&update["content"]) },
                "toolcall_start" => {
                    let call = &update["block"];
                    Event::CallBegins { block, call: text(&call["id"]), tool: text(&call["name"]) }
                }
                "toolcall_delta" => Event::CallGrows { block, delta: text(&update["delta"]) },
                _ => return None,
            })
        }
        "host_tool_call" => {
            let arguments = frame["arguments"].clone();
            let [id, call, tool] = ["id", "toolCallId", "toolName"].map(|field| text(&frame[field]));
            Some(Event::Call { id, call, tool, arguments })
        }
        "host_tool_cancel" => Some(Event::Cancel { id: text(&frame["targetId"]) }),
        _ => None,
    }
}
