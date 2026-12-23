//! What a call of `speak` or `delegate` returns to the assistant. What a report returns
//! depends on the state of the conversation, so the machine answers that itself.

use gruve_events::{Purpose, WorkerId};

use crate::worker_name;

/// An unhurried reading voice.
const CHARACTERS_PER_SECOND: usize = 15;

/// `characters` is the length of the text that is read.
pub fn speaking(characters: usize, purpose: Purpose) -> String {
    let seconds = characters.div_ceil(CHARACTERS_PER_SECOND);
    let afterwards = match purpose {
        Purpose::Reading => "You will be told when it has ended.",
        Purpose::Answer | Purpose::Question => "Their reply, if any, arrives as your next message.",
    };

    let unit = if seconds == 1 { "second" } else { "seconds" };
    format!("Speaking, about {seconds} {unit}. End your turn. {afterwards}")
}

pub fn worker_started(worker: WorkerId) -> String {
    format!(
        "Worker {} started. Its result arrives as a message. \
         End your turn unless you have more to start.",
        worker_name(worker)
    )
}

/// An error: the worker never existed, or is no longer kept.
pub fn unknown_worker(worker: WorkerId) -> String {
    format!(
        "There is no worker {}. Start a new one, and tell it everything it needs.",
        worker_name(worker)
    )
}

/// An error: `speak` named a worker that left nothing for reading aloud.
pub fn nothing_to_read(worker: WorkerId) -> String {
    let name = worker_name(worker);
    format!("Worker {name} left no text for reading aloud. Ask {name} for one, or give `text`.")
}
