//! The NeoPi process and its protocol: commands go in and frames come out, one JSON object
//! per line. The protocol is described in NeoPi's `docs/rpc.md`.

use std::collections::BTreeSet;
use std::fs;
use std::pin::Pin;

use anyhow::{Context, anyhow, bail, ensure};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncBufRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::time::Instant;

use crate::frames::Frames;
use crate::launch::{Launch, SETTINGS, complete};
use crate::stderr::LastWords;

struct Process {
    last_words: LastWords,
    /// Kills the process when dropped. The newest message may then be missing from the session.
    child: Child,
    /// NeoPi watches the settings in it for as long as it runs.
    _settings: TempDir,
}

/// The names in a list of tools, for comparing and for reading.
fn name_tools(tools: &[Value]) -> BTreeSet<&str> {
    let names = tools.iter().map(|tool| &tool["name"]);
    names.map(|name| name.as_str().unwrap_or("?")).collect()
}

pub struct NeoPi {
    frames: Frames,
    input: Pin<Box<dyn AsyncWrite + Send>>,
    process: Option<Process>,
    /// The optional commands that it said it knows.
    capabilities: Vec<Value>,
    operator: bool,
    /// Why there are no more frames, and since when.
    ended: Option<(String, Instant)>,
}

impl NeoPi {
    /// Needs a running Tokio, which reads the error output.
    pub fn launch(launch: &Launch) -> anyhow::Result<Self> {
        Self::launch_with_tools(launch, false)
    }

    /// Enable NeoPi's own agents and local tools for a trusted desktop.
    pub fn launch_with_tools(launch: &Launch, operator: bool) -> anyhow::Result<Self> {
        Self::configured(launch, operator, None)
    }

    /// Only the Live operator can attest a realtime handoff at the provider boundary.
    pub fn launch_live(launch: &Launch) -> anyhow::Result<Self> {
        let runtime = launch
            .working_folder
            .parent()
            .context("Missing Live runtime")?;
        Self::configured(launch, true, Some(runtime.join("converse.sock")))
    }

    fn configured(
        launch: &Launch,
        operator: bool,
        live_socket: Option<std::path::PathBuf>,
    ) -> anyhow::Result<Self> {
        ensure!(
            launch.working_folder.is_dir(),
            "there is no folder {}",
            launch.working_folder.display()
        );
        // --tools would prevent registering RPC host tools. Select the built-ins with
        // NeoPi's session API and keep the extension available across new_session.
        let folder = tempfile::tempdir().context("making room for the assistant")?;
        let extension = folder.path().join("number-one.js");
        fs::write(&extension, include_str!("number-one.js"))?;
        let mut command = launch.command(operator, folder.path())?;
        command.env_remove("GRUVE_OPERATOR");
        command.env_remove("GRUVE_TASK_GUIDE");
        command.env_remove("GRUVE_VOICE_SESSIONS");
        command.env_remove("GRUVE_LIVE_SOCKET");
        if let Some(path) = live_socket {
            command.env("GRUVE_LIVE_SOCKET", path);
        }
        if operator {
            command.env("GRUVE_OPERATOR", "1");
            if let Some((_, guide)) = launch.instructions.split_once("\n## Task tool usage\n") {
                // Use the very same revision as this session's instructions.
                let file = folder.path().join("task-tool.md");
                fs::write(&file, format!("## Task tool usage\n{guide}"))?;
                command.env("GRUVE_TASK_GUIDE", file);
            }
            let voice_config = launch.working_folder.join(".omp/config.yml");
            if voice_config.is_file() {
                // A resumed session may restore its old cwd and reload project
                // settings. CLI overlays remain in effect across that change.
                command.arg("--config").arg(voice_config);
                if let Some(session) = &launch.conversation {
                    command.env("GRUVE_VOICE_SESSIONS", session.folder());
                }
            }
        }
        command.arg("-e").arg(extension);
        let settings = if operator {
            // Make the complete MCP catalog callable directly instead of
            // requiring a voice model to discover shell-mounted commands.
            "tools:\n  commands: false\nbash:\n  enabled: true\nasync:\n  enabled: true\n"
        } else {
            "tools:\n  xdev: false\nbash:\n  enabled: true\n  autoBackground:\n    enabled: false\n"
        };
        Self::run_in(command, settings, folder, operator)
    }

    /// Starts any NeoPi, not just the assistant's. The command brings what is special about it, and
    /// `settings` are added to GRUVE's own. They come before the person's and count for this
    /// process alone.
    pub fn run(command: Command, settings: &str) -> anyhow::Result<Self> {
        let folder = tempfile::tempdir().context("making room for the settings")?;
        Self::run_in(command, settings, folder, false)
    }

    fn run_in(
        mut command: Command,
        settings: &str,
        folder: TempDir,
        operator: bool,
    ) -> anyhow::Result<Self> {
        let settings_file = folder.path().join("settings.yml");
        fs::write(&settings_file, format!("{SETTINGS}{settings}"))
            .context("writing the settings")?;

        complete(&mut command, &settings_file, operator);
        let program = command.as_std().get_program().display().to_string();
        let mut child = command
            .spawn()
            .with_context(|| format!("starting {program}"))?;
        let output = child.stdout.take().context("no output")?;
        let input = child.stdin.take().context("no input")?;
        let errors = child.stderr.take().context("no error output")?;

        let mut neopi = Self::over(BufReader::new(output), input);
        neopi.operator = operator;
        neopi.process = Some(Process {
            last_words: LastWords::listen(errors),
            child,
            _settings: folder,
        });
        Ok(neopi)
    }

    /// Speaks the protocol over any pair of streams, so that a test needs no process.
    pub fn over(
        output: impl AsyncBufRead + Send + 'static,
        input: impl AsyncWrite + Send + 'static,
    ) -> Self {
        Self {
            frames: Frames::new(output),
            input: Box::pin(input),
            process: None,
            capabilities: vec![],
            operator: false,
            ended: None,
        }
    }

    /// Register the selected voice tools without shadowing the operator's
    /// native task, messaging or session controls.
    pub async fn greet(&mut self, tools: Vec<Value>, events: &[&str]) -> anyhow::Result<Value> {
        self.begin().await?;

        // An essential tool is in every request. Others may have to be discovered first.
        let tools: Vec<_> = tools
            .into_iter()
            .filter(|tool| !self.operator || tool["name"] != "delegate")
            .map(|mut tool| {
                tool["loadMode"] = json!("essential");
                tool
            })
            .collect();
        self.request(json!({"type": "set_host_tools", "tools": tools}))
            .await?;

        let mut wanted = name_tools(&tools);
        wanted.extend(["bash", "read"]);
        if self.operator {
            wanted.extend([
                "task",
                "irc",
                "ctl",
                "voice_window",
                "voice_threads",
                "gruve",
                "gruve_profile",
                "gruve_conversations",
                "t3_code",
            ]);
        }
        let state = self.check_tools(wanted).await?;
        self.choose_events(events).await?;
        Ok(state)
    }

    /// Waits until NeoPi is ready. The first thing to do with one that has just been started.
    pub async fn begin(&mut self) -> anyhow::Result<()> {
        let ready = loop {
            let frame = self.next_frame().await?;
            if frame["type"] == "ready" {
                break frame;
            }
        };
        self.capabilities = ready["capabilities"]
            .as_array()
            .cloned()
            .unwrap_or_default();

        // From here on, large frames arrive in chunks instead of being cut.
        self.request(json!({"type": "negotiate_protocol", "protocolVersion": 2}))
            .await?;
        Ok(())
    }

    /// The basic assistant must have exactly these tools. The operator needs them
    /// as a minimum and inherits the rest of the person's configured harness.
    pub async fn check_tools(&mut self, wanted: BTreeSet<&str>) -> anyhow::Result<Value> {
        let state = self
            .request(json!({"type": "get_state", "includeDump": true}))
            .await?;
        let given = state["dumpTools"]
            .as_array()
            .context("this NeoPi does not say which tools the assistant has")?;
        let given = name_tools(given);
        ensure!(
            if self.operator {
                wanted.is_subset(&given) && !given.contains("delegate")
            } else {
                wanted == given
            },
            "the assistant should have the tools {wanted:?}, but NeoPi gives it {given:?}"
        );
        Ok(state)
    }

    /// NeoPi sends no other events from now on, and of a growing message only what is new.
    pub async fn choose_events(&mut self, events: &[&str]) -> anyhow::Result<()> {
        let filter = json!({
            "type": "set_event_filter", "events": events, "messageUpdates": "delta",
        });
        self.request(filter).await?;
        Ok(())
    }

    /// While it runs. GRUVE finds the sound that it plays by this.
    pub fn process_id(&self) -> Option<u32> {
        self.process.as_ref()?.child.id()
    }

    /// Whether it knows an optional command. Only after the greeting.
    pub fn can(&self, capability: &str) -> bool {
        self.capabilities.iter().any(|known| known == capability)
    }

    /// Sends a command and waits for what it returns. Every other frame that arrives meanwhile
    /// is lost, so this is only for the time before the first prompt.
    pub async fn request(&mut self, mut command: Value) -> anyhow::Result<Value> {
        let kind = command["type"].clone();
        command["id"] = kind.clone();
        self.send(&command).await?;

        loop {
            let mut frame = self.next_frame().await?;
            if frame["type"] != "response" || frame["id"] != kind {
                continue;
            }
            if frame["success"] != true {
                bail!("NeoPi refused {kind}: {}", frame["error"]);
            }
            return Ok(frame["data"].take());
        }
    }

    /// Must not be dropped halfway, or NeoPi would receive half a command.
    pub async fn send(&mut self, command: &Value) -> anyhow::Result<()> {
        self.input
            .write_all(format!("{command}\n").as_bytes())
            .await?;
        Ok(self.input.flush().await?)
    }

    /// Kills NeoPi and waits until it is gone. Dropping it only does the first, and then the next
    /// one can still find its session held. A script that starts NeoPi must hand over to it with
    /// `exec`, or only the script is waited for.
    pub async fn end(self) -> anyhow::Result<()> {
        if let Some(mut process) = self.process
            && process.child.try_wait()?.is_none()
        {
            process.child.kill().await?;
        }
        Ok(())
    }

    /// The next frame, or the reason why there are no more. May be dropped halfway.
    pub async fn next_frame(&mut self) -> anyhow::Result<Value> {
        let (why, since) = match &self.ended {
            Some(ended) => ended.clone(),
            None => match self.frames.next().await {
                Ok(frame) => return Ok(frame),
                // Kept first, because the wait below may be dropped.
                Err(why) => self
                    .ended
                    .insert((format!("{why:#}"), Instant::now()))
                    .clone(),
            },
        };

        let ended = anyhow!(why);
        let last_words = match &mut self.process {
            Some(process) => process.last_words.explain(since).await,
            None => String::new(),
        };
        Err(match last_words.is_empty() {
            true => ended,
            false => ended.context(last_words),
        })
    }
}
