//! A Live call borrows the microphone. It never borrows Number One's conversation.
//! The warm operator is driven on its own task so the ordinary wake loop never
//! has to wait for WebRTC, a model response or an RPC shutdown.

mod captions;
mod debug;
mod profile;
mod rpc;
mod speech;

use gruve_events::{LiveCaption, LiveSource};
use gruve_neopi::Launch;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::clock::Clock;
use crate::handle::{Arrived, Input};
pub(crate) use profile::{Settings, read};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum LiveCommand {
    Start,
    Stop,
    Mute,
    Unmute,
}

pub(crate) type Reply = oneshot::Sender<Result<serde_json::Value, &'static str>>;

/// What the task that drives the call is asked to do.
enum Order {
    Call(LiveCommand),
    /// Whether the frontend can be heard. Answered once the sound server has confirmed it.
    Speech {
        muted: bool,
        reply: Reply,
    },
    /// Leave the backend's session for an older one, or for an empty one without a file.
    Session(Option<std::path::PathBuf>),
}

/// What came of a change of the backend's session.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Changed {
    Done,
    /// A call began first. Ask again when it is over.
    Later,
    Failed(&'static str),
}

/// Kept separate from status and normal event subscribers. The Debug
/// payload is available only on an explicit read of an opted-in capture.
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Control {
    Display {
        preview: Option<bool>,
        monitor: Option<String>,
    },
    /// The frontend's voice. The microphone has [`LiveCommand::Mute`].
    Speech {
        muted: bool,
    },
    DebugStart,
    DebugStop,
    DebugClear,
    DebugRead {
        id: Option<u64>,
    },
    Verify {
        sha256: String,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Preparing,
    Ready,
    Connecting,
    Listening,
    Working,
    Speaking,
    Muted,
    Ending,
    Failed,
    Offline,
}

impl Phase {
    pub fn active(self) -> bool {
        matches!(
            self,
            Self::Connecting
                | Self::Listening
                | Self::Working
                | Self::Speaking
                | Self::Muted
                | Self::Ending
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Preparing => "Preparing the Live backend",
            Self::Ready => "Ready",
            Self::Connecting => "Connecting",
            Self::Listening => "Listening",
            Self::Working => "Working",
            Self::Speaking => "Speaking",
            Self::Muted => "Microphone muted",
            Self::Ending => "Disconnecting",
            Self::Failed => "Call failed",
            Self::Offline => "Backend offline",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct LiveStatus {
    pub wake: String,
    pub voice: String,
    pub model: String,
    pub backend: String,
    pub thinking: String,
    pub phase: Phase,
    pub backend_busy: bool,
    /// The frontend cannot be heard. It still listens, unless `phase` is muted.
    #[serde(default)]
    pub speech_muted: bool,
    #[serde(default)]
    pub preview: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor: Option<String>,
    #[serde(default)]
    pub debug: bool,
    #[serde(default)]
    pub handoffs: usize,
    #[serde(default)]
    pub latest_handoff: u64,
    #[serde(default)]
    pub verified_handoff: bool,
    #[serde(default)]
    pub debug_overflow: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

impl LiveStatus {
    pub fn describe(&self) -> String {
        if let Some(why) = &self.problem {
            format!("GPT Live · {why}")
        } else if self.phase == Phase::Ready {
            format!("GPT Live · Say “{}” to start.", self.wake)
        } else {
            let mut voice = self.voice.clone();
            if let Some(first) = voice.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            let speech = if self.speech_muted {
                " · Speech muted"
            } else {
                ""
            };
            format!("GPT Live · {voice} · {}{speech}", self.phase.label())
        }
    }
}

pub(crate) enum Update {
    Phase(u64, Phase, Option<&'static str>),
    Caption(u64, LiveCaption),
    Handoff(u64, String),
    Busy(bool),
    Speech(u64, bool),
    Session(Changed),
    Offline(&'static str),
}

struct Notify {
    tx: mpsc::WeakUnboundedSender<Arrived>,
    clock: Clock,
    debug: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Notify {
    fn tell(&self, update: Update) {
        if let Some(tx) = self.tx.upgrade() {
            let _ = tx.send(Arrived {
                input: Input::LiveChanged(update),
                at_ms: self.clock.now_ms(),
            });
        }
    }
}

pub(crate) struct Live {
    pub status: LiveStatus,
    updates: tokio::sync::watch::Sender<LiveStatus>,
    epoch: u64,
    pub captions: captions::Buffer,
    debug: debug::Debug,
    capture: std::sync::Arc<std::sync::atomic::AtomicBool>,
    commands: mpsc::UnboundedSender<(u64, Order)>,
    worker: JoinHandle<()>,
}

impl Live {
    pub fn new(
        settings: Settings,
        launch: Launch,
        tx: mpsc::WeakUnboundedSender<Arrived>,
        clock: Clock,
    ) -> Self {
        let (commands, rx) = mpsc::unbounded_channel();
        let capture = std::sync::Arc::default();
        let worker = tokio::spawn(rpc::run(
            launch,
            settings.voice.clone(),
            rx,
            Notify {
                tx,
                clock,
                debug: std::sync::Arc::clone(&capture),
            },
        ));
        let status = LiveStatus {
            phase: Phase::Preparing,
            backend_busy: false,
            speech_muted: false,
            preview: true,
            monitor: None,
            debug: false,
            handoffs: 0,
            latest_handoff: 0,
            verified_handoff: false,
            debug_overflow: false,
            wake: settings.wake,
            model: settings.model,
            voice: settings.voice,
            backend: settings.backend,
            thinking: settings.thinking,
            problem: None,
        };
        let (updates, _) = tokio::sync::watch::channel(status.clone());
        Self {
            epoch: 0,
            captions: Default::default(),
            debug: Default::default(),
            capture,
            commands,
            worker,
            status,
            updates,
        }
    }

    pub fn follow(&self) -> tokio::sync::watch::Receiver<LiveStatus> {
        self.updates.subscribe()
    }

    fn publish(&mut self) {
        self.capture
            .store(self.debug.enabled, std::sync::atomic::Ordering::Release);
        self.status.debug = self.debug.enabled;
        self.status.handoffs = self.debug.count();
        self.status.latest_handoff = self.debug.latest();
        self.status.verified_handoff = self.debug.verified();
        self.status.debug_overflow = self.debug.overflow;
        self.updates.send_if_modified(|last| {
            if last == &self.status {
                return false;
            }
            last.clone_from(&self.status);
            true
        });
    }

    pub fn forget(&mut self) {
        self.captions.clear();
        self.debug.clear();
        self.publish();
    }

    pub fn configure(&mut self, change: Control) -> Result<serde_json::Value, &'static str> {
        match change {
            Control::Display { monitor, preview } => {
                if let Some(name) = monitor {
                    if !self.status.phase.active() || self.status.phase == Phase::Ending {
                        return Err("Open a call first. New calls always use the primary monitor.");
                    }
                    if name.trim().is_empty()
                        || name.len() > 128
                        || name.chars().any(char::is_control)
                    {
                        return Err("Choose a connected monitor.");
                    }
                    self.status.monitor = (!name.eq_ignore_ascii_case("primary")).then_some(name);
                }
                if let Some(show) = preview {
                    self.status.preview = show;
                    if !show {
                        self.captions.clear();
                    }
                }
            }
            Control::Speech { .. } => return Err("Only the call itself can change its speech."),
            Control::DebugStart => {
                if matches!(self.status.phase, Phase::Ending | Phase::Offline) {
                    return Err("Wait for the Live backend to be ready.");
                }
                if !self.debug.enabled {
                    self.debug.clear();
                    self.debug.enabled = true;
                }
            }
            Control::DebugStop => self.debug.enabled = false,
            Control::DebugClear => self.debug.clear(),
            Control::DebugRead { id } => return Ok(self.debug.read(id)),
            Control::Verify { sha256 } => {
                let matched = self.debug.verify(&sha256);
                if matched {
                    self.publish();
                }
                return Ok(serde_json::json!({"matched":matched}));
            }
        }
        self.publish();
        Ok(serde_json::json!(&self.status))
    }

    /// Reserve audio synchronously, before another wake or a desktop action
    /// can get into the queue. Only the matching call can release it.
    pub fn control(&mut self, command: LiveCommand) -> Result<(), &'static str> {
        let phase = self.status.phase;
        let next = match command {
            LiveCommand::Start => match phase {
                Phase::Preparing => return Err("The Live backend is still starting."),
                Phase::Offline => {
                    return Err("The Live backend is offline. Restart the voice service.");
                }
                Phase::Ready | Phase::Failed => {
                    if !self.debug.enabled {
                        self.debug.clear();
                    }
                    self.epoch += 1;
                    Phase::Connecting
                }
                _ => return Err("A Live call is already open."),
            },
            LiveCommand::Stop if phase == Phase::Ending || !phase.active() => return Ok(()),
            LiveCommand::Stop => Phase::Ending,
            LiveCommand::Mute | LiveCommand::Unmute => {
                if !matches!(
                    phase,
                    Phase::Listening | Phase::Speaking | Phase::Working | Phase::Muted
                ) {
                    return Err("Wait for a connected Live call.");
                }
                phase
            }
        };
        self.commands
            .send((self.epoch, Order::Call(command)))
            .map_err(|_| "The Live backend stopped.")?;
        self.status.phase = next;
        if next == Phase::Ending {
            self.debug.enabled = false;
        }
        self.status.problem = None;
        self.publish();
        Ok(())
    }

    /// The call answers for itself, because the sound server takes a moment to confirm it.
    pub fn speech(&self, muted: bool, reply: Reply) {
        if let Err(mpsc::error::SendError((_, Order::Speech { reply, .. }))) = self
            .commands
            .send((self.epoch, Order::Speech { muted, reply }))
        {
            let _ = reply.send(Err("The Live backend stopped."));
        }
    }

    /// Whether the backend can leave its session now: no call, and no turn of its own.
    pub fn is_free(&self) -> bool {
        matches!(self.status.phase, Phase::Ready | Phase::Failed) && !self.status.backend_busy
    }

    /// The answer arrives as [`Update::Session`].
    pub fn change_session(&self, target: Option<std::path::PathBuf>) -> bool {
        self.commands
            .send((self.epoch, Order::Session(target)))
            .is_ok()
    }

    pub fn update(&mut self, change: Update) -> Option<LiveCaption> {
        match change {
            // The conversation follows this one itself.
            Update::Session(_) => return None,
            Update::Phase(epoch, phase, problem) => {
                if epoch != self.epoch || self.status.phase == Phase::Ending && phase.active() {
                    return None;
                }
                self.status.phase = phase;
                self.status.problem = problem.map(str::to_owned);
            }
            Update::Busy(busy) => self.status.backend_busy = busy,
            Update::Speech(epoch, muted) => {
                if epoch == self.epoch {
                    self.status.speech_muted = muted;
                }
            }
            Update::Handoff(epoch, text) => {
                if epoch == self.epoch
                    && self.status.phase.active()
                    && self.status.phase != Phase::Ending
                {
                    self.debug.capture(text);
                }
            }
            Update::Caption(epoch, mut turn) => {
                if epoch != self.epoch
                    || !self.status.preview
                    || !self.status.phase.active()
                    || self.status.phase == Phase::Ending
                {
                    return None;
                }
                turn.speaker = match turn.source {
                    LiveSource::User => "You".into(),
                    LiveSource::Assistant => {
                        let mut voice = self.status.voice.clone();
                        if let Some(initial) = voice.get_mut(..1) {
                            initial.make_ascii_uppercase();
                        }
                        voice
                    }
                    LiveSource::Backend => "Epsilon".into(),
                };
                return self.captions.set(turn.clone()).then_some(turn);
            }
            Update::Offline(why) => {
                self.status.phase = Phase::Offline;
                self.status.backend_busy = false;
                self.status.problem = Some(why.into());
            }
        }
        if !self.status.phase.active() {
            self.status.monitor = None;
            self.status.speech_muted = false;
        }
        if matches!(
            self.status.phase,
            Phase::Ending | Phase::Offline | Phase::Failed
        ) {
            self.debug.enabled = false;
        }
        self.publish();
        None
    }

    pub async fn close(self) {
        drop(self.commands);
        let mut worker = self.worker;
        if tokio::time::timeout(std::time::Duration::from_secs(4), &mut worker)
            .await
            .is_err()
        {
            worker.abort();
            let _ = worker.await;
        }
    }
}
