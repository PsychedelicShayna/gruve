//! NeoPi as a subprocess, spoken to over its RPC protocol: one JSON object per line in each direction.
//!
//! The protocol is described in NeoPi's `docs/rpc.md`. OMP speaks the same one and is the fallback.

use std::path::{Path, PathBuf};
use std::pin::{Pin, pin};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio::time::Instant;

use super::chunks::Chunks;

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
    /// Where it writes a transcript of the session. Without one it keeps nothing of it.
    pub sessions: Option<PathBuf>,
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
        command.args(["--mode", "rpc", "--no-title", "--no-tools", "--no-lsp"]);
        command.args(["--no-extensions", "--no-skills", "--no-rules", "--no-context-files"]);
        let omp = self.program.file_name() == Some(Path::new("omp").as_os_str());
        // Every start begins a new session, kept or not: nothing here resumes one. OMP is not known to take the folder.
        match self.sessions.as_ref().filter(|_| !omp) {
            Some(folder) => command.arg("--session-dir").arg(folder),
            None => command.arg("--no-session"),
        };
        if !omp {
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
    /// How a `command` went: its response, or `Late` when none came in time. A response that still comes after that
    /// is told as well, so a command can get two of these.
    Reply {
        id: u64,
        /// Its `type`, as it was sent.
        command: String,
        result: Result<Value, Refusal>,
    },
}

/// Why a command brought nothing back.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// This assistant does not have the command.
    Unknown,
    /// It has the command and says why not this time.
    Refused(String),
    /// No response came in time. Whatever the command was for may still have happened.
    Late,
    /// There is no assistant, or it went away before it answered.
    Away,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Unknown => f.write_str("The assistant does not know how to do that."),
            Refusal::Refused(why) => f.write_str(why),
            Refusal::Late => f.write_str("The assistant took too long to answer that."),
            Refusal::Away => f.write_str("The assistant is not running."),
        }
    }
}

/// A command that waits for its response.
struct Pending {
    id: u64,
    command: String,
    until: Instant,
    /// It was given up, and is only kept to recognise its response if that still comes.
    late: bool,
}

/// How many commands that were given up are kept. An assistant that answers none of them is not kept track of forever.
const LATE: usize = 32;

/// How long a command may take. Listing the models waits until the assistant has found them all.
const PATIENCE: Duration = Duration::from_secs(30);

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
    /// The commands that are not answered yet, in the order they were sent.
    pending: Vec<Pending>,
    commands: u64,
    /// How long a command may take from now on.
    pub patience: Duration,
    /// The optional features it announced when it became ready.
    capabilities: Vec<String>,
    /// A frame that comes in pieces.
    chunks: Chunks,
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
            pending: vec![],
            commands: 0,
            patience: PATIENCE,
            capabilities: vec![],
            chunks: Chunks::default(),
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
        let ready = loop {
            let frame = self.read().await?;
            if frame["type"] == "ready" {
                break frame;
            }
        };
        let capabilities = ready["capabilities"].as_array().into_iter().flatten();
        self.capabilities = capabilities.filter_map(|name| name.as_str().map(str::to_owned)).collect();
        if ready["supportedProtocolVersions"].as_array().is_some_and(|versions| versions.contains(&json!(2))) {
            // From then on a long response comes in pieces instead of not at all. If this is refused, it stays as it was.
            let _ = self.request(json!({"id": "protocol", "type": "negotiate_protocol", "protocolVersion": 2})).await;
        }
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

    /// Sends a command and waits for its response. Returns what that holds. Only for the time before the first prompt,
    /// because it drops every other frame that comes meanwhile. After that, `command` is the way.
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

    /// Sends a command without waiting for it: a `type` and what else that command takes, with no `id`. Returns the
    /// number of the command. Its outcome comes from `next` as a `Reply` with that number, in time or not.
    pub fn command(&mut self, mut payload: Value) -> anyhow::Result<u64> {
        let command = payload["type"].as_str().context("a command needs a `type`")?.to_owned();
        self.commands += 1;
        payload["id"] = format!("{COMMAND}{}", self.commands).into();
        self.write(&payload)?;
        let until = Instant::now() + self.patience;
        self.pending.push(Pending { id: self.commands, command, until, late: false });
        Ok(self.commands)
    }

    /// The optional features this assistant announced when it became ready.
    pub fn capabilities(&self) -> &[String] {
        &self.capabilities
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
            let late = self.pending.iter().filter(|pending| !pending.late).map(|pending| pending.until).min();
            let frame = tokio::select! {
                biased;
                // First, or an assistant that keeps talking would keep a command waiting for as long as it does.
                () = until(late) => {
                    let i = self.pending.iter().position(|pending| !pending.late && Some(pending.until) == late)?;
                    self.pending[i].late = true;
                    let (id, command) = (self.pending[i].id, self.pending[i].command.clone());
                    if self.pending.iter().filter(|pending| pending.late).count() > LATE {
                        // The oldest of them is the first.
                        self.pending.retain({
                            let mut first = true;
                            move |pending| !(pending.late && std::mem::take(&mut first))
                        });
                    }
                    return Some(Event::Reply { id, command, result: Err(Refusal::Late) });
                }
                // Dropped halfway by `select!`, this loses nothing: the reader keeps an unfinished line.
                frame = self.read() => frame.ok()?,
            };
            if let Some(id) = command(&frame) {
                // One that is not waited for was given up too long ago.
                if let Some(i) = self.pending.iter().position(|pending| pending.id == id) {
                    let Pending { id, command, .. } = self.pending.remove(i);
                    return Some(Event::Reply { id, command, result: reply(&frame) });
                }
            } else if let Some(event) = live(&frame) {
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
            if let Some(frame) = serde_json::from_str(&line).ok().and_then(|frame| self.chunks.take(frame)) {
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
const COMMAND: &str = "command-";

/// Never resolves without a time, so that `select!` keeps waiting for the assistant.
pub async fn until(time: Option<Instant>) {
    match time {
        Some(time) => tokio::time::sleep_until(time).await,
        None => std::future::pending().await,
    }
}

/// The number of the command that this is the response to.
fn command(frame: &Value) -> Option<u64> {
    let id = frame["id"].as_str().filter(|_| frame["type"] == "response")?;
    id.strip_prefix(COMMAND)?.parse().ok()
}

/// What a response brings: its data, which some commands do not have, or why there is none.
fn reply(frame: &Value) -> Result<Value, Refusal> {
    if frame["success"] == true {
        return Ok(frame["data"].clone());
    }
    let why = frame["error"].as_str().unwrap_or("The assistant refused.");
    Err(if why.starts_with("Unknown command") { Refusal::Unknown } else { Refusal::Refused(why.to_owned()) })
}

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

#[cfg(test)]
mod tests {
    use super::*;

    fn arguments(program: &str, sessions: Option<&str>) -> Vec<String> {
        let launch = Launch {
            program: program.into(),
            model: None,
            thinking: "low".into(),
            instructions: "Paint.".into(),
            sessions: sessions.map(PathBuf::from),
        };
        launch.command().as_std().get_args().map(|argument| argument.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn a_session_is_kept_only_in_a_folder_that_was_asked_for() {
        let plain = arguments("npi", None);
        assert!(plain.contains(&"--no-session".to_owned()) && !plain.contains(&"--session-dir".to_owned()));
        let kept = arguments("npi", Some("/kept/sessions"));
        assert!(!kept.contains(&"--no-session".to_owned()), "{kept:?}");
        let at = kept.iter().position(|argument| argument == "--session-dir").expect("it names the folder");
        assert_eq!(kept[at + 1], "/kept/sessions");
        // OMP is not known to take a folder, so it keeps nothing.
        assert!(arguments("omp", Some("/kept/sessions")).contains(&"--no-session".to_owned()));
    }
}
