//! How NeoPi is started.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::process::Command;

use crate::Conversation;

/// Settings for this process alone, which come before the person's own.
///
/// By default NeoPi repeats a request ten times. While the connection is lost, that takes minutes
/// in which the person hears nothing.
///
/// Memory can add tools, keep what the person says and delay the first turn.
pub(crate) const SETTINGS: &str = "\
retry:
  maxRetries: 2
memory:
  backend: 'off'
autolearn:
  enabled: false
speechgen:
  enabled: false
dev:
  autoqa: false
";

#[derive(Clone, Debug)]
pub struct Launch {
    pub program: PathBuf,
    /// NeoPi's own default if absent.
    pub model: Option<String>,
    pub thinking: String,
    /// The system prompt. NeoPi takes a single line for the name of a file if there is one.
    pub instructions: String,
    /// Either the empty working folder or the operator's dedicated NeoPi project.
    pub working_folder: PathBuf,
    /// Where the conversation is kept. If absent, it is forgotten when the process ends.
    pub conversation: Option<Conversation>,
}

impl Launch {
    /// What only the assistant needs. [`crate::NeoPi::run`] adds the rest.
    pub(crate) fn command(&self, operator: bool) -> anyhow::Result<Command> {
        let mut command = Command::new(&self.program);

        // The person cannot see a terminal prompt. Only the main assistant gets a shell.
        command.args(["--approval-mode", "yolo"]);

        match &self.conversation {
            None => {
                command.arg("--no-session");
            }
            Some(conversation) => {
                command.arg("--session-dir").arg(conversation.folder());
                match conversation.find_current()? {
                    Some(file) => command.arg("--session").arg(file),
                    None => command.arg("--new-session"),
                };
            }
        }

        if let Some(model) = &self.model {
            command.args(["--model", model]);
        }
        command.args(["--thinking", &self.thinking]);
        let flag = if operator {
            "--append-system-prompt"
        } else {
            "--system-prompt"
        };
        command.args([flag, &self.instructions]);
        command.current_dir(&self.working_folder);
        command.env("GRUVE_CONVERSE", std::env::current_exe()?);
        Ok(command)
    }
}

/// What every NeoPi gets that GRUVE starts. The person's own additions stay with the person.
pub(crate) fn complete(command: &mut Command, settings: &Path, operator: bool) {
    command.args(["--mode", "rpc", "--exit-with-parent"]);
    command.args(["--no-title", "--no-ui"]);
    if !operator {
        command.args(["--no-lsp", "--no-mcp", "--no-extensions"]);
        command.args(["--no-skills", "--no-rules", "--no-context-files"]);
    }
    command.arg("--config").arg(settings);

    // NeoPi's own reports about its tools go to its makers, and could quote the person.
    command.env("PI_AUTO_QA", "0");

    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
}
