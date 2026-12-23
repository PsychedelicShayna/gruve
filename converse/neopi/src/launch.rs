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
/// The others can each give the assistant tools of NeoPi's own, in spite of `--no-tools`; a memory
/// does so when it is switched on while NeoPi runs. It would also keep what the person says, add
/// what it knows to the instructions, and can hold up the first turn. `externalThinking` can add a
/// tool later, for some models.
///
/// An advisor and a chronicler are further models that follow the conversation. The chronicler
/// also keeps a record of it.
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
externalThinking: false
advisor:
  enabled: false
chronicler:
  enabled: false
";

#[derive(Clone, Debug)]
pub struct Launch {
    pub program: PathBuf,
    /// NeoPi's own default if absent.
    pub model: Option<String>,
    pub thinking: String,
    /// The system prompt. NeoPi takes a single line for the name of a file if there is one.
    pub instructions: String,
    /// Should be empty, or the settings of a project in it would apply.
    pub working_folder: PathBuf,
    /// Where the conversation is kept. If absent, it is forgotten when the process ends.
    pub conversation: Option<Conversation>,
}

impl Launch {
    /// `settings` is a file with [`SETTINGS`].
    pub(crate) fn command(&self, settings: &Path) -> anyhow::Result<Command> {
        let mut command = Command::new(&self.program);
        command.args(["--mode", "rpc", "--exit-with-parent"]);

        // The caller's tools are the only ones, and the caller checks what they do. NeoPi would
        // otherwise ask somebody for permission before each call, and nobody would see it.
        command.args(["--no-tools", "--approval-mode", "yolo"]);
        command.args(["--no-title", "--no-lsp", "--no-mcp", "--no-extensions"]);
        command.args(["--no-skills", "--no-rules", "--no-context-files"]);
        command.arg("--config").arg(settings);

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
        command.args(["--system-prompt", &self.instructions]);

        // NeoPi's own reports about its tools go to its makers, and could quote the person.
        command.env("PI_AUTO_QA", "0");

        command
            .current_dir(&self.working_folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        Ok(command)
    }
}
