//! Tells the conversation when the dictation service is at work, so that nothing that is dictated
//! becomes a part of an order.

use std::path::Path;
use std::thread;
use std::time::Duration;

use gruve_events::Event;
use gruve_sound::dictation::follow_activity;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::Handle;
use crate::complain::complain;

const RECONNECT_AFTER: Duration = Duration::from_secs(1);

/// Stays with the dictation service across its restarts, until nobody wants to know any more.
fn watch(socket: &Path, is_dictating: &UnboundedSender<bool>) {
    let mut last_problem = None;
    // Optional until the first report. Once active, only an explicit idle
    // status can reopen the microphone, including across a broken connection.
    let mut paused = false;
    while !is_dictating.is_closed() {
        let result = follow_activity(socket, |active| {
            if paused != active {
                paused = active;
                let _ = is_dictating.send(active);
            }
        });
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

async fn pass_on(mut is_dictating: UnboundedReceiver<bool>, handle: Handle) {
    while let Some(active) = is_dictating.recv().await {
        if handle.tell(Event::Dictation { active }).await.is_none() {
            break;
        }
    }
}

/// It only listens. Nothing changes for the dictation service.
pub fn follow_dictation(socket: &Path, handle: Handle) -> std::io::Result<()> {
    let (sender, is_dictating) = unbounded_channel();
    let socket = socket.to_owned();
    thread::Builder::new()
        .name("dictation".into())
        .spawn(move || watch(&socket, &sender))?;
    tokio::spawn(pass_on(is_dictating, handle));
    Ok(())
}
