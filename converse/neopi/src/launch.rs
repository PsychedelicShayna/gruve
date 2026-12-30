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
    pub(crate) fn command(&self, operator: bool, private: &Path) -> anyhow::Result<Command> {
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
        if operator {
            // An explicit CLI appendix suppresses NeoPi's discovery. Compose
            // the selected local appendix with the voice instructions ourselves.
            // Pass a private filename, never the user's material in ps output.
            let global = std::env::var_os("PI_CODING_AGENT_DIR")
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .or_else(|| std::env::home_dir().map(|p| p.join(".omp/agent")));
            let composed =
                operator_prompt(&self.working_folder, global.as_deref(), &self.instructions)?;
            let file = private.join("operator.md");
            std::fs::write(&file, composed)?;
            command.arg("--append-system-prompt").arg(file);
        } else {
            command.args(["--system-prompt", &self.instructions]);
        }
        command.current_dir(&self.working_folder);
        command.env("GRUVE_CONVERSE", std::env::current_exe()?);
        Ok(command)
    }
}

fn operator_prompt(project: &Path, global: Option<&Path>, voice: &str) -> anyhow::Result<String> {
    let local = project.join(".omp/APPEND_SYSTEM.md");
    for path in std::iter::once(local).chain(global.map(|p| p.join("APPEND_SYSTEM.md"))) {
        if path.try_exists()? {
            let prefix = std::fs::read_to_string(path)?;
            return Ok(format!("{prefix}\n\n{voice}"));
        }
    }
    Ok(voice.to_owned())
}

#[test]
fn explicit_voice_guidance_preserves_neopi_appendix_precedence() {
    let root = tempfile::tempdir().unwrap();
    let me = root.path().join("personal");
    let project = root.path().join("project");
    std::fs::create_dir(&me).unwrap();
    std::fs::create_dir_all(project.join(".omp")).unwrap();
    let append = || operator_prompt(&project, Some(&me), "voice instructions").unwrap();
    assert_eq!(append(), "voice instructions");
    std::fs::write(me.join("APPEND_SYSTEM.md"), "owner clause").unwrap();
    assert_eq!(append(), "owner clause\n\nvoice instructions");
    std::fs::write(project.join(".omp/APPEND_SYSTEM.md"), "project clause").unwrap();
    assert_eq!(append(), "project clause\n\nvoice instructions");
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
