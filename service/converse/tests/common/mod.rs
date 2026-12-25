//! A conversation in a temporary folder, on a clock that runs only while everybody waits.

#![allow(dead_code, reason = "every test file uses its own part of this")]

use gruve_converse::{Conversation, Handle, Subscription};
use gruve_events::{Envelope, Event, Line, Snapshot};
use gruve_journal::Journal;
use tempfile::TempDir;

pub struct World {
    pub folder: TempDir,
    pub handle: Handle,
    pub events: Subscription,
}

/// The snapshot that every subscription begins with.
pub async fn read_snapshot(events: &mut Subscription) -> Snapshot {
    match events.next().await {
        Some(Line::Snapshot { snapshot, .. }) => snapshot,
        other => panic!("not a snapshot: {other:?}"),
    }
}

pub async fn begin() -> World {
    let folder = tempfile::tempdir().unwrap();
    let journal = Journal::open(&folder.path().join("state"), &folder.path().join("run")).unwrap();
    let (conversation, handle) = Conversation::new(journal);
    tokio::spawn(conversation.run());

    let mut events = handle.subscribe(None).await.unwrap();
    read_snapshot(&mut events).await;
    World {
        folder,
        handle,
        events,
    }
}

impl World {
    pub async fn tell(&self, event: Event) -> u64 {
        self.handle.tell(event).await.expect("it goes on")
    }

    pub async fn type_in(&self, text: &str) -> u64 {
        let text = text.to_owned();
        self.tell(Event::Typed { text }).await
    }

    pub async fn next(&mut self) -> Envelope {
        match self.events.next().await {
            Some(Line::Event(envelope)) => envelope,
            other => panic!("not an event: {other:?}"),
        }
    }

    /// Everything up to and including the first event that fits.
    pub async fn wait_for(&mut self, fits: impl Fn(&Event) -> bool) -> Vec<Envelope> {
        let mut seen = Vec::new();
        loop {
            let envelope = self.next().await;
            let is_found = fits(&envelope.event);
            seen.push(envelope);
            if is_found {
                return seen;
            }
        }
    }
}
