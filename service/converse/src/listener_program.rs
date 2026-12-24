//! Starts `gruve-listen`, the program that hears the microphone.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::UnixStream;
use tokio::process::{Child, ChildStderr, Command};
use tokio::task::JoinHandle;
use tokio::time::timeout;

use crate::listener::{ListenerLauncher, Program, Running, Stream};

const NAME: &str = "gruve-listen";
const LINES_KEPT: usize = 3;
const LAST_WORDS_LIMIT: Duration = Duration::from_secs(1);

/// Reads the error output for as long as the program lives. If nobody did, a full pipe would stop
/// it.
async fn read_last_lines(errors: ChildStderr) -> VecDeque<String> {
    let mut errors = BufReader::new(errors).lines();
    let mut last = VecDeque::new();
    while let Ok(Some(line)) = errors.next_line().await {
        if last.len() == LINES_KEPT {
            last.pop_front();
        }
        last.push_back(line);
    }
    last
}

struct Process {
    /// Killed when dropped. Its recorder then ends too, because nobody takes the sound.
    child: Child,
    last_lines: JoinHandle<VecDeque<String>>,
}

impl Program for Process {
    fn explain(&mut self) -> Pin<Box<dyn Future<Output = String> + Send + '_>> {
        Box::pin(async {
            // Its output has ended, so it is ending or stuck.
            let _ = self.child.start_kill();
            let reading = timeout(LAST_WORDS_LIMIT, &mut self.last_lines).await;
            let lines = Vec::from(reading.unwrap_or(Ok(VecDeque::new())).unwrap_or_default());
            match lines.is_empty() {
                true => "it ended without a word".to_owned(),
                false => lines.join("\n"),
            }
        })
    }
}

/// The one beside this program, so that both are from the same build. Otherwise the one in `PATH`.
fn find_program() -> PathBuf {
    let beside = std::env::current_exe().map(|own| own.with_file_name(NAME));
    match beside {
        Ok(beside) if beside.is_file() => beside,
        _ => NAME.into(),
    }
}

/// `socket` is where the program answers. More arguments can choose a file in place of the
/// microphone.
pub fn launch_listener(socket: PathBuf, more: Vec<String>) -> ListenerLauncher {
    Box::new(move || {
        let (socket, more) = (socket.clone(), more.clone());
        Box::pin(async move {
            let program = find_program();
            let mut child = Command::new(&program)
                .arg("live")
                .arg("--control")
                .arg(&socket)
                .args(more)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .with_context(|| format!("starting {}", program.display()))?;
            let events = child.stdout.take().context("it has no output")?;
            let errors = child.stderr.take().context("it has no error output")?;
            Ok(Running {
                events: Box::new(events),
                connect: Arc::new(move || {
                    let socket = socket.clone();
                    Box::pin(async move {
                        let stream = UnixStream::connect(&socket).await?;
                        Ok(Box::new(stream) as Box<dyn Stream>)
                    })
                }),
                program: Box::new(Process {
                    child,
                    last_lines: tokio::spawn(read_last_lines(errors)),
                }),
            })
        })
    })
}
