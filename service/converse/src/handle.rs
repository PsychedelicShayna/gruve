//! How the rest of the program reaches a running conversation.

use std::collections::VecDeque;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use gruve_events::{Envelope, Event, Line, Snapshot, UttId, VERSION};
use gruve_session::Screen;
use gruve_steps::Ended;
use tokio::sync::broadcast::{self, error::RecvError};
use tokio::sync::{mpsc, oneshot};

use crate::Status;
use crate::agent::Report;
use crate::clock::Clock;
use crate::listener;
use crate::work::Scouted;

/// What arrives at the loop.
pub enum Input {
    Live {
        command: crate::LiveCommand,
        accepted: oneshot::Sender<Result<(), &'static str>>,
    },
    LiveChanged(crate::live::Update),
    LiveControl(crate::live::Control, crate::live::Reply),
    WatchLive(oneshot::Sender<Option<tokio::sync::watch::Receiver<crate::LiveStatus>>>),
    /// Something happened. The number it gets goes back.
    Event {
        event: Event,
        number: oneshot::Sender<Result<u64, &'static str>>,
    },
    Screen(Screen),
    DictationStarted(bool),
    Review(Option<String>),
    Submitted(bool),
    Judged(u64, crate::wake::Verdict),
    /// The person picked a kept order.
    Choose {
        utt: UttId,
        send: bool,
        number: oneshot::Sender<Result<u64, NotKept>>,
    },
    Subscribe {
        after: Option<u64>,
        preview: bool,
        start: oneshot::Sender<Start>,
    },
    Agent(Report),
    Listener(listener::Report),
    /// The words of an order were repaired, or could not be. `cause` is the event that asked.
    Repaired {
        event: Event,
        cause: u64,
    },
    /// Exact steps were done, or not.
    Worked(Ended),
    /// What a scout does, or that it has finished.
    Scouted(Scouted),
    /// Whether this PC plays anything beside GRUVE's own sounds.
    PcAudio {
        playing: bool,
    },
    Status {
        status: oneshot::Sender<Status>,
    },
    Conversations(oneshot::Sender<Vec<crate::Listed>>),
    ChangeConversation(
        crate::conversation::Change,
        oneshot::Sender<Result<serde_json::Value, String>>,
    ),
    End,
}

/// It was sent again or dropped meanwhile, or it never existed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotKept(pub UttId);

pub struct Arrived {
    pub input: Input,
    pub at_ms: u64,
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
    inputs: mpsc::UnboundedSender<Arrived>,
    clock: Clock,
    end: Arc<OnceLock<Snapshot>>,
}

impl Handle {
    pub(crate) fn new(
        inputs: mpsc::UnboundedSender<Arrived>,
        clock: Clock,
        end: Arc<OnceLock<Snapshot>>,
    ) -> Handle {
        Handle { inputs, clock, end }
    }

    /// Nothing if the conversation has ended.
    fn send(&self, input: Input) -> Option<()> {
        let at_ms = self.clock.now_ms();
        self.inputs.send(Arrived { input, at_ms }).ok()
    }

    /// Hands over an event and returns its number.
    pub async fn tell(&self, event: Event) -> Option<u64> {
        self.deliver(event).await?.ok()
    }

    pub(crate) async fn deliver(&self, event: Event) -> Option<Result<u64, &'static str>> {
        let (number, its_number) = oneshot::channel();
        self.send(Input::Event { event, number })?;
        its_number.await.ok()
    }

    /// Deliver a change from the owner's login session monitor, outside the client socket.
    pub fn screen_changed(&self, screen: Screen) -> bool {
        self.send(Input::Screen(screen)).is_some()
    }

    pub(crate) fn review(&self, id: Option<String>) -> bool {
        self.send(Input::Review(id)).is_some()
    }

    /// The physical key does not need an RPC receipt. A weak sender lets
    /// the service end normally without waiting for another key press. The
    /// grab ends with its X server, so it is taken again from the next one.
    pub(crate) fn register_hush(&self, display: &str) -> bool {
        let Ok(mut key) = gruve_desk::HushKey::register(display) else {
            return false;
        };
        let display = display.to_owned();
        let sender = self.inputs.downgrade();
        let clock = self.clock;
        std::thread::Builder::new()
            .name("voice-hush".into())
            .spawn(move || {
                loop {
                    key.listen(|| {
                        let event = Event::User {
                            command: gruve_events::Command::YieldVoice,
                        };
                        let (number, _) = oneshot::channel();
                        sender.upgrade().is_some_and(|tx| {
                            tx.send(Arrived {
                                input: Input::Event { event, number },
                                at_ms: clock.now_ms(),
                            })
                            .is_ok()
                        })
                    });
                    key = loop {
                        if sender.upgrade().is_none() {
                            return;
                        }
                        std::thread::sleep(Duration::from_secs(2));
                        if let Ok(next) = gruve_desk::HushKey::register(&display) {
                            break next;
                        }
                    };
                }
            })
            .is_ok()
    }

    /// Sends a kept order again or drops it, and returns the number of that event.
    pub async fn choose_kept(&self, utt: UttId, send: bool) -> Option<Result<u64, NotKept>> {
        let (number, its_number) = oneshot::channel();
        self.send(Input::Choose { utt, send, number })?;
        its_number.await.ok()
    }

    async fn start_from(&self, after: Option<u64>, preview: bool) -> Option<Start> {
        let (start, its_start) = oneshot::channel();
        self.send(Input::Subscribe {
            after,
            preview,
            start,
        })?;
        its_start.await.ok()
    }

    /// For a subscriber that has missed something. After the end, only a snapshot is left.
    async fn start_again(&self, preview: bool) -> Option<Start> {
        if let Some(start) = self.start_from(None, preview).await {
            return Some(start);
        }
        Some(Start {
            snapshot: self.end.get()?.clone(),
            missed: Vec::new(),
            live: broadcast::Sender::new(1).subscribe(),
        })
    }

    pub async fn ask_status(&self) -> Option<Status> {
        let (status, its_status) = oneshot::channel();
        self.send(Input::Status { status })?;
        its_status.await.ok()
    }

    /// The open one first.
    pub async fn list_conversations(&self) -> Option<Vec<crate::Listed>> {
        let (reply, list) = oneshot::channel();
        self.send(Input::Conversations(reply))?;
        list.await.ok()
    }

    /// Opens, begins or renames a conversation. The answer has a sentence for the person.
    pub async fn change_conversation(
        &self,
        change: crate::conversation::Change,
    ) -> Option<Result<serde_json::Value, String>> {
        let (reply, result) = oneshot::channel();
        self.send(Input::ChangeConversation(change, reply))?;
        result.await.ok()
    }

    pub(crate) async fn live(
        &self,
        command: crate::LiveCommand,
    ) -> Option<Result<(), &'static str>> {
        let (accepted, receipt) = oneshot::channel();
        self.send(Input::Live { command, accepted })?;
        receipt.await.ok()
    }

    pub(crate) async fn watch_live(
        &self,
    ) -> Option<tokio::sync::watch::Receiver<crate::LiveStatus>> {
        let (sender, reply) = oneshot::channel();
        self.send(Input::WatchLive(sender))?;
        reply.await.ok()?
    }

    pub(crate) async fn control_live(
        &self,
        change: crate::live::Control,
    ) -> Option<Result<serde_json::Value, &'static str>> {
        let (tx, rx) = oneshot::channel();
        self.send(Input::LiveControl(change, tx))?;
        rx.await.ok()
    }

    /// Follows the conversation. `after` is the last number that the subscriber has seen.
    pub async fn subscribe(&self, after: Option<u64>) -> Option<Subscription> {
        let start = self.start_from(after, false).await?;
        Some(Subscription::begin(self.clone(), start, false))
    }

    pub(crate) async fn preview(&self) -> Option<Subscription> {
        let start = self.start_from(None, true).await?;
        Some(Subscription::begin(self.clone(), start, true))
    }

    /// Ends the conversation, and returns once it has ended. An order that is under way stays
    /// where it is in the journal.
    pub async fn end(&self) {
        // If this fails, it has ended already.
        let _ = self.send(Input::End);
        self.inputs.closed().await;
    }
}

/// A snapshot, and then every event. If the reader is too slow for that, a new snapshot takes
/// the place of what it missed.
pub struct Subscription {
    handle: Handle,
    preview: bool,
    ready: VecDeque<Line>,
    live: broadcast::Receiver<Envelope>,
    /// It has missed events, and has no new snapshot yet.
    is_behind: bool,
}

impl Subscription {
    fn begin(handle: Handle, start: Start, preview: bool) -> Subscription {
        let snapshot = Line::Snapshot {
            v: VERSION,
            snapshot: start.snapshot,
        };
        let missed = start.missed.into_iter().map(Line::Event);
        Subscription {
            handle,
            preview,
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
            let start = self.handle.start_again(self.preview).await?;
            *self = Subscription::begin(self.handle.clone(), start, self.preview);
        }
        self.ready.pop_front()
    }
}
