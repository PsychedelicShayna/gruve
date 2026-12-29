//! Part hands: using the page. One window at a time holds a lease; while it does, it gets live pictures and its pointer
//! and keys go to the page.
//!
//! skeleton: the shapes are agreed, the bodies refuse. The part builds them.

use std::sync::Mutex;

use serde_json::Value;

use super::{Browser, Refusal, Viewer};

/// The right of one window to use one page. Its number is told to that window only, and input has to name it.
#[derive(Clone, Debug, PartialEq)]
pub struct Lease {
    pub id: u64,
    pub page: String,
    /// The window it is bound to, by [`Viewer::id`]. It ends with that window's connection.
    pub viewer: u64,
}

/// Where a page can be sent by a word or a key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Travel {
    Back,
    Reload,
}

/// What the part remembers: who has the hands, and the stream to them.
#[derive(Default)]
pub struct Hands {
    lease: Mutex<Option<Lease>>,
}

impl Hands {
    /// The lease that is out, if any.
    pub fn out(&self) -> Option<Lease> {
        self.lease.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }
}

/// What the act of taking the hands does, after it was allowed: reveals the page, gives `viewer` the lease and starts
/// the live pictures. `room` is the size of the window in its own points, which the page is laid out for.
pub async fn take(_browser: &Browser, _viewer: &Viewer, _page: &str, _room: [f32; 2]) -> Result<Lease, Refusal> {
    Err(Refusal::NotYet("hands"))
}

/// What the act of navigating does, after it was allowed. The lease has to be the one that is out, and `viewer`'s.
pub async fn travel(_browser: &Browser, _viewer: &Viewer, _lease: u64, _how: Travel) -> Result<(), Refusal> {
    Err(Refusal::NotYet("hands"))
}

/// Takes the hands away from one page, or from all: every key and button is released in the page, the stream stops,
/// a still is taken unless the page is covered, and the window hears that the lease is over. Covering calls this, and it
/// must do nothing when no lease is out.
pub fn release(_browser: &Browser, _page: Option<&str>) {}

/// A window has gone. If it had the hands, they are released as above.
pub fn left(_browser: &Browser, _viewer: &Viewer) {}

/// Everything a window says on its socket that is not `reveal` or `cover`: `hands`, `release`, `input`, `ack` and
/// `navigate`. It must not wait: the door reads the next message only after this returned, and that may be `cover`.
pub fn heard(_browser: &Browser, _viewer: &Viewer, message: &Value) -> Result<(), Refusal> {
    match message["type"].as_str() {
        Some("hands" | "release" | "input" | "ack" | "navigate") => Err(Refusal::NotYet("hands")),
        _ => Ok(()),
    }
}
