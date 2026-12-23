//! What NeoPi writes to its error output. A session that another process holds is reported
//! only there, so this is where to look when NeoPi does not start.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::task::JoinHandle;
use tokio::time::{Instant, timeout_at};

const LINES_KEPT: usize = 20;

/// Reads the error output for as long as the process lives. If nobody did, a full pipe would
/// stop NeoPi.
pub struct LastWords {
    lines: Arc<Mutex<VecDeque<String>>>,
    reader: JoinHandle<()>,
}

impl LastWords {
    pub fn listen(output: impl AsyncRead + Unpin + Send + 'static) -> Self {
        let lines = Arc::new(Mutex::new(VecDeque::new()));
        let kept = lines.clone();

        let reader = tokio::spawn(async move {
            let mut output = BufReader::new(output);
            let mut line = vec![];

            while output
                .read_until(b'\n', &mut line)
                .await
                .is_ok_and(|bytes| bytes > 0)
            {
                let mut kept = kept.lock().expect("nobody panics with this lock");
                if kept.len() == LINES_KEPT {
                    kept.pop_front();
                }
                kept.push_back(String::from_utf8_lossy(&line).trim_end().to_owned());
                line.clear();
            }
        });

        Self { lines, reader }
    }

    /// Why the process ended, in a sentence if it gave a known reason, otherwise in its own
    /// words. `ended` is when that was noticed: a caller that asks again does not wait anew.
    pub async fn explain(&mut self, ended: Instant) -> String {
        // The last lines may still be on their way.
        if !self.reader.is_finished() {
            let _ = timeout_at(ended + Duration::from_secs(1), &mut self.reader).await;
        }

        let lines = self.lines.lock().expect("nobody panics with this lock");
        lines
            .iter()
            .find_map(|line| explain_startup_error(line))
            .unwrap_or_else(|| lines.iter().cloned().collect::<Vec<_>>().join("\n"))
    }
}

fn explain_startup_error(line: &str) -> Option<String> {
    let error: Value = serde_json::from_str(line).ok()?;
    if error["type"] != "startup_error" {
        return None;
    }

    Some(match error["code"].as_str() {
        // Zero means that the holder is not known.
        Some("session_in_use") => match error["pid"].as_u64() {
            None | Some(0) => "another NeoPi holds this conversation".to_owned(),
            Some(pid) => format!("another NeoPi, process {pid}, holds this conversation"),
        },
        _ => format!("NeoPi could not start: {line}"),
    })
}
