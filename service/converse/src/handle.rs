//! How the rest of the program reaches a running conversation.

use std::collections::VecDeque;

use gruve_events::{Envelope, Event, Line, Snapshot, VERSION};
use tokio::sync::broadcast::{self, error::RecvError};
use tokio::sync::{mpsc, oneshot};

/// What arrives at the loop from outside.
pub enum Input {
    /// Something happened. The number it gets goes back.
    Event {
        event: Event,
        number: oneshot::Sender<u64>,
    },
    Subscribe {
        after: Option<u64>,
        start: oneshot::Sender<Start>,
    },
}

/// Where a subscription begins. All parts are from the same moment, so nothing is missing or
/// double between them.
pub struct Start {
    pub snapshot: Snapshot,
    pub missed: Vec<Envelope>,
    pub live: broadcast::Receiver<Envelope>,
}

/// After the conversation has ended, every call returns nothing.
#[derive(Clone)]
pub struct Handle {
    inputs: mpsc::UnboundedSender<Input>,
}

impl Handle {
    pub fn new(inputs: mpsc::UnboundedSender<Input>) -> Handle {
        Handle { inputs }
    }

    /// Hands over an event and returns its number.
    pub async fn tell(&self, event: Event) -> Option<u64> {
        let (number, its_number) = oneshot::channel();
        self.inputs.send(Input::Event { event, number }).ok()?;
        its_number.await.ok()
    }

    async fn start_from(&self, after: Option<u64>) -> Option<Start> {
        let (start, its_start) = oneshot::channel();
        self.inputs.send(Input::Subscribe { after, start }).ok()?;
        its_start.await.ok()
    }

    /// Follows the conversation. `after` is the last number that the subscriber has seen.
    pub async fn subscribe(&self, after: Option<u64>) -> Option<Subscription> {
        let start = self.start_from(after).await?;
        Some(Subscription::begin(self.clone(), start))
    }
}

/// A snapshot, and then every event. If the reader is too slow for that, a new snapshot takes
/// the place of what it missed.
pub struct Subscription {
    handle: Handle,
    ready: VecDeque<Line>,
    live: broadcast::Receiver<Envelope>,
    /// It has missed events, and has no new snapshot yet.
    is_behind: bool,
}

impl Subscription {
    fn begin(handle: Handle, start: Start) -> Subscription {
        let snapshot = Line::Snapshot {
            v: VERSION,
            snapshot: start.snapshot,
        };
        let missed = start.missed.into_iter().map(Line::Event);
        Subscription {
            handle,
            ready: std::iter::once(snapshot).chain(missed).collect(),
            live: start.live,
            is_behind: false,
        }
    }

    /// The next line, or nothing once the conversation has ended. May be dropped halfway.
    pub async fn next(&mut self) -> Option<Line> {
        if self.ready.is_empty() && !self.is_behind {
            match self.live.recv().await {
                Ok(envelope) => return Some(Line::Event(envelope)),
                Err(RecvError::Closed) => return None,
                // Noted first, because the wait below may be dropped.
                Err(RecvError::Lagged(_)) => self.is_behind = true,
            }
        }
        if self.is_behind {
            let start = self.handle.start_from(None).await?;
            *self = Subscription::begin(self.handle.clone(), start);
        }
        self.ready.pop_front()
    }
}
