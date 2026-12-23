//! NeoPi as a subprocess, spoken to over its RPC protocol: one JSON object per line in each direction.
//!
//! The protocol is described in NeoPi's `docs/rpc.md`. OMP speaks the same one and is the fallback.

use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;

use anyhow::{Context, anyhow, bail};
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, Command};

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
        command.args(["--thinking", &self.thinking, "--system-prompt", &self.instructions]);
        if let Some(model) = &self.model {
            command.args(["--model", model]);
        }
        // Away from any project, whose settings would otherwise apply.
        command.current_dir(std::env::temp_dir());
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
        command
    }
}

/// A tool the assistant can call. The canvas carries it out.
pub struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    pub parameters: Value,
}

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
        tool: String,
    },
    CallGrows {
        block: String,
        delta: String,
    },
    /// A complete call, which waits for an answer.
    Call {
        id: String,
        tool: String,
        arguments: Value,
    },
    /// The assistant finished with a prompt.
    Answered {
        problem: Option<String>,
    },
}

pub struct NeoPi {
    output: Lines<Pin<Box<dyn AsyncBufRead + Send>>>,
    input: Pin<Box<dyn AsyncWrite + Send>>,
    prompts: u64,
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
        Self { output: output.lines(), input: Box::pin(input), prompts: 0, _child: None }
    }

    /// Waits until the assistant is ready, then hands it the tools.
    pub async fn greet(&mut self, tools: &[Tool]) -> anyhow::Result<()> {
        while self.read().await?["type"] != "ready" {}
        let tools: Vec<_> = tools
            .iter()
            .map(|t| {
                // `essential` keeps a tool in every request; others may have to be discovered first.
                json!({"name": t.name, "label": t.name, "description": t.description, "parameters": t.parameters, "loadMode": "essential"})
            })
            .collect();
        self.request(json!({"id": "tools", "type": "set_host_tools", "tools": tools})).await?;
        let events = json!({"id": "events", "type": "set_event_filter", "events": ["message_update"], "messageUpdates": "delta"});
        self.request(events).await
    }

    /// Sends a command and waits for its response. Only for the time before the first prompt.
    async fn request(&mut self, command: Value) -> anyhow::Result<()> {
        self.write(&command).await?;
        loop {
            let frame = self.read().await?;
            if frame["type"] == "response" && frame["id"] == command["id"] {
                if frame["success"] == true {
                    return Ok(());
                }
                bail!("{} was refused: {}", command["type"], frame["error"]);
            }
        }
    }

    pub async fn prompt(&mut self, message: String) -> anyhow::Result<()> {
        self.prompts += 1;
        // If the assistant is busy, the words reach it at the next opportunity instead of after everything else.
        let id = format!("prompt-{}", self.prompts);
        self.write(&json!({"id": id, "type": "prompt", "message": message, "streamingBehavior": "steer"})).await
    }

    /// Ends the answer, together with words that still wait for their turn. A plain `abort` would go on with those.
    pub async fn stop(&mut self) -> anyhow::Result<()> {
        self.write(&json!({"type": "abort_and_restore_queue"})).await
    }

    pub async fn answer(&mut self, call: String, result: Result<String, String>) -> anyhow::Result<()> {
        let is_error = result.is_err();
        let text = result.unwrap_or_else(|error| error);
        let content = json!({"content": [{"type": "text", "text": text}]});
        self.write(&json!({"type": "host_tool_result", "id": call, "result": content, "isError": is_error})).await
    }

    /// The next thing the assistant does, or `None` once it is gone.
    pub async fn next(&mut self) -> Option<Event> {
        loop {
            // Dropped halfway by `select!`, this loses nothing: the reader keeps an unfinished line.
            let frame = self.read().await.ok()?;
            if let Some(event) = understand(&frame) {
                return Some(event);
            }
        }
    }

    async fn read(&mut self) -> anyhow::Result<Value> {
        loop {
            let line = self.output.next_line().await?.ok_or_else(|| anyhow!("it ended"))?;
            // Anything that is not JSON is stray output of some library.
            if let Ok(frame) = serde_json::from_str(&line) {
                return Ok(frame);
            }
        }
    }

    async fn write(&mut self, command: &Value) -> anyhow::Result<()> {
        self.input.write_all(format!("{command}\n").as_bytes()).await?;
        Ok(self.input.flush().await?)
    }
}

fn understand(frame: &Value) -> Option<Event> {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    match frame["type"].as_str()? {
        "message_update" => {
            let update = &frame["assistantMessageEvent"];
            let block = format!("{}:{}", text(&frame["messageId"]), update["contentIndex"]);
            Some(match update["type"].as_str()? {
                "text_delta" => Event::Say { block, delta: text(&update["delta"]) },
                "text_end" => Event::Said { block, text: text(&update["content"]) },
                "toolcall_start" => Event::CallBegins { block, tool: text(&update["block"]["name"]) },
                "toolcall_delta" => Event::CallGrows { block, delta: text(&update["delta"]) },
                _ => return None,
            })
        }
        "host_tool_call" => {
            let arguments = frame["arguments"].clone();
            Some(Event::Call { id: text(&frame["id"]), tool: text(&frame["toolName"]), arguments })
        }
        // Every prompt gets exactly one of these, also when it fails before it reaches the model.
        "prompt_result" => {
            let failed = frame["status"] == "error";
            let problem =
                failed.then(|| frame["error"]["message"].as_str().unwrap_or("The assistant failed.").to_owned());
            Some(Event::Answered { problem })
        }
        _ => None,
    }
}
