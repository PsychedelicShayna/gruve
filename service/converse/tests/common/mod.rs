//! A conversation in a temporary folder, on a clock that runs only while everybody waits.

#![allow(dead_code, reason = "every test file uses its own part of this")]

pub mod music;
pub mod neopi;
pub mod room;

use std::time::Duration;

use gruve_aloud::Voice;
use gruve_converse::{
    Conversation, Handle, Helpers, Launcher, ListenerLauncher, Repairer, Speaker, Subscription,
};
use gruve_events::{Cue, Envelope, Event, Line, Snapshot};
use gruve_journal::Journal;
use gruve_sound::{Pack, Tape};
use tempfile::TempDir;
use tokio::task::JoinHandle;
use tokio::time::timeout;

/// Longer than any sound lasts, and shorter than anything the machine waits for twice.
const QUIET: Duration = Duration::from_secs(4);

pub struct World {
    pub folder: TempDir,
    pub handle: Handle,
    /// Nothing if the test runs the conversation itself.
    pub running: Option<JoinHandle<()>>,
    pub events: Subscription,
}

/// The snapshot that every subscription begins with.
pub async fn read_snapshot(events: &mut Subscription) -> Snapshot {
    match events.next().await {
        Some(Line::Snapshot { snapshot, .. }) => snapshot,
        other => panic!("not a snapshot: {other:?}"),
    }
}

/// A conversation whose assistant cannot be started.
pub async fn begin() -> World {
    begin_with(without_a_program()).await
}

pub fn without_a_program() -> Launcher {
    Box::new(|_| Box::pin(async { anyhow::bail!("there is no program") }))
}

/// It takes forever to start.
pub fn without_a_listener() -> ListenerLauncher {
    Box::new(|| Box::pin(std::future::pending()))
}

/// A conversation that does not run yet.
pub fn prepare(folder: &TempDir, launcher: Launcher) -> (Conversation, Handle) {
    prepare_with(
        folder,
        launcher,
        without_a_listener(),
        None,
        Helpers::default(),
    )
}

pub fn prepare_with(
    folder: &TempDir,
    launcher: Launcher,
    listener: ListenerLauncher,
    repairer: Option<Repairer>,
    helpers: Helpers,
) -> (Conversation, Handle) {
    let speaker = Speaker::on_tape(Pack::built_in(), Tape::default());
    prepare_speaking(folder, launcher, listener, repairer, helpers, speaker)
}

fn prepare_speaking(
    folder: &TempDir,
    launcher: Launcher,
    listener: ListenerLauncher,
    repairer: Option<Repairer>,
    helpers: Helpers,
    speaker: Speaker,
) -> (Conversation, Handle) {
    let journal = Journal::open(&folder.path().join("state"), &folder.path().join("run")).unwrap();
    Conversation::new(
        journal,
        launcher,
        gruve_converse::Listening::new(listener),
        repairer,
        helpers,
        speaker,
        Vec::new(),
    )
    .unwrap()
}

pub async fn begin_with(launcher: Launcher) -> World {
    begin_listening(launcher, without_a_listener()).await
}

pub async fn begin_listening(launcher: Launcher, listener: ListenerLauncher) -> World {
    begin_with_all(launcher, listener, None, Helpers::default()).await
}

pub async fn begin_repairing(
    launcher: Launcher,
    listener: ListenerLauncher,
    repairer: Option<Repairer>,
) -> World {
    begin_with_all(launcher, listener, repairer, Helpers::default()).await
}

pub async fn begin_with_help(
    launcher: Launcher,
    listener: ListenerLauncher,
    helpers: Helpers,
) -> World {
    begin_with_all(launcher, listener, None, helpers).await
}

async fn begin_with_all(
    launcher: Launcher,
    listener: ListenerLauncher,
    repairer: Option<Repairer>,
    helpers: Helpers,
) -> World {
    let folder = tempfile::tempdir().unwrap();
    let (conversation, handle) = prepare_with(&folder, launcher, listener, repairer, helpers);
    run(folder, conversation, handle).await
}

/// The voice is heard on the tape. It lives outside of the clock of the test, which must not be
/// paused.
pub async fn begin_with_voice(
    launcher: Launcher,
    listener: ListenerLauncher,
    voice: Box<dyn Voice>,
    tape: Tape,
) -> World {
    let folder = tempfile::tempdir().unwrap();
    let speaker = Speaker::on_tape(Pack::built_in(), tape).with_voice(voice);
    let helpers = Helpers::default();
    let (conversation, handle) =
        prepare_speaking(&folder, launcher, listener, None, helpers, speaker);
    run(folder, conversation, handle).await
}

pub async fn run(folder: TempDir, conversation: Conversation, handle: Handle) -> World {
    let running = tokio::spawn(conversation.run());

    let mut events = handle.subscribe(None).await.unwrap();
    read_snapshot(&mut events).await;
    World {
        folder,
        handle,
        running: Some(running),
        events,
    }
}

impl World {
    /// The service dies in the middle of whatever it does, and is started again. What it publishes
    /// at once is in the snapshot.
    pub async fn crash(self, launcher: Launcher, listener: ListenerLauncher) -> (World, Snapshot) {
        self.crash_with_help(launcher, listener, Helpers::default())
            .await
    }

    pub async fn crash_with_help(
        self,
        launcher: Launcher,
        listener: ListenerLauncher,
        helpers: Helpers,
    ) -> (World, Snapshot) {
        let running = self.running.expect("it runs on its own");
        running.abort();
        let _ = running.await;
        let (conversation, handle) = prepare_with(&self.folder, launcher, listener, None, helpers);
        let running = tokio::spawn(conversation.run());
        let mut events = handle.subscribe(None).await.unwrap();
        let snapshot = read_snapshot(&mut events).await;
        let world = World {
            folder: self.folder,
            handle,
            running: Some(running),
            events,
        };
        (world, snapshot)
    }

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

    /// Everything until nothing happens any more.
    pub async fn settle(&mut self) -> Vec<Envelope> {
        let mut seen = Vec::new();
        while let Ok(envelope) = timeout(QUIET, self.next()).await {
            seen.push(envelope);
        }
        seen
    }
}

/// The sounds that were heard, in order.
pub fn find_cues(events: &[Envelope]) -> Vec<&'static str> {
    events
        .iter()
        .filter_map(|envelope| match envelope.event {
            Event::CuePlayed { cue } => Some(Cue::name(cue)),
            _ => None,
        })
        .collect()
}
