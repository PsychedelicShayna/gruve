//! Tells the conversation when the dictation service is at work, so that nothing that is dictated
//! becomes a part of an order. Only a distinct local wake can start the recorder.

use serde_json::{Value, json};
use std::path::Path;
use std::thread;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

use gruve_events::Event;
use gruve_sound::dictation::follow_recording;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::Handle;
use crate::complain::complain;

const RECONNECT_AFTER: Duration = Duration::from_secs(1);

pub(crate) struct Start {
    pub id: String,
    pub window: u32,
    pub submit: bool,
    pub judge: bool,
}

/// The daily recorder owns its microphone and a post-processor. A missing
/// reply must never be retried as a toggle.
impl Start {
    pub async fn request(self, socket: &Path) -> bool {
        let request = json!({"command": "voice-start", "id": self.id, "window": self.window,
                             "submit": self.submit, "review": self.submit, "judge": self.judge});
        let result = tokio::time::timeout(Duration::from_secs(8), exchange(socket, request)).await;
        matches!(result, Ok(Ok(data)) if data["recording"].is_u64())
    }
}

pub(crate) async fn exchange(socket: &Path, request: Value) -> anyhow::Result<Value> {
    let mut stream = UnixStream::connect(socket).await?;
    let mut bytes = serde_json::to_vec(&request)?;
    bytes.push(b'\n');
    stream.write_all(&bytes).await?;
    let mut reply = String::new();
    BufReader::new(stream.take(16_384))
        .read_line(&mut reply)
        .await?;
    let response: Value = serde_json::from_str(&reply)?;
    anyhow::ensure!(response["ok"] == true, "Recorder declined request");
    Ok(response["result"].clone())
}

/// Stays with the dictation service across its restarts, until nobody wants to know any more.
enum Change {
    Active(bool),
    Review(Option<String>),
}

fn watch(socket: &Path, is_dictating: &UnboundedSender<Change>) {
    let mut last_problem = None;
    // Optional until the first report. Once active, only an explicit idle
    // status can reopen the microphone, including across a broken connection.
    let mut paused = false;
    let mut pending = None;
    while !is_dictating.is_closed() {
        let result = follow_recording(socket, |active, review| {
            if paused != active {
                paused = active;
                let _ = is_dictating.send(Change::Active(active));
            }
            if review != pending {
                pending = review;
                let _ = is_dictating.send(Change::Review(pending.clone()));
            }
        });
        if pending.take().is_some() {
            let _ = is_dictating.send(Change::Review(None));
        }
        // Whoever does not dictate has no such service, and that is no reason to complain.
        let problem = result.err().map(|why| format!("{why:#}"));
        if let Some(problem) = &problem
            && socket.exists()
            && last_problem.as_ref() != Some(problem)
        {
            complain("the dictation service", problem);
        }
        last_problem = problem;
        thread::sleep(RECONNECT_AFTER);
    }
}

async fn pass_on(mut is_dictating: UnboundedReceiver<Change>, handle: Handle) {
    while let Some(change) = is_dictating.recv().await {
        match change {
            Change::Active(active) => {
                if handle.tell(Event::Dictation { active }).await.is_none() {
                    break;
                }
            }
            Change::Review(id) => {
                if !handle.review(id) {
                    break;
                }
            }
        }
    }
}

/// Monitor recording ownership independently of any voice activation.
pub fn follow_dictation(socket: &Path, handle: Handle) -> std::io::Result<()> {
    let (sender, is_dictating) = unbounded_channel();
    let socket = socket.to_owned();
    thread::Builder::new()
        .name("dictation".into())
        .spawn(move || watch(&socket, &sender))?;
    tokio::spawn(pass_on(is_dictating, handle));
    Ok(())
}
