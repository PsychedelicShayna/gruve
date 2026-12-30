//! A Live call borrows the microphone. It never borrows Number One's conversation.
//! The warm operator is driven on its own task so the ordinary wake loop never
//! has to wait for WebRTC, a model response or an RPC shutdown.

mod profile;
mod rpc;

use gruve_neopi::Launch;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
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
            format!("GPT Live · {voice} · {}", self.phase.label())
        }
    }
}

pub(crate) enum Update {
    Phase(u64, Phase, Option<&'static str>),
    Busy(bool),
    Offline(&'static str),
}

struct Notify {
    tx: mpsc::WeakUnboundedSender<Arrived>,
    clock: Clock,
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
    commands: mpsc::UnboundedSender<(u64, LiveCommand)>,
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
        let worker = tokio::spawn(rpc::run(
            launch,
            settings.voice.clone(),
            rx,
            Notify { tx, clock },
        ));
        let status = LiveStatus {
            phase: Phase::Preparing,
            backend_busy: false,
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
            commands,
            worker,
            status,
            updates,
        }
    }

    pub fn follow(&self) -> tokio::sync::watch::Receiver<LiveStatus> {
        self.updates.subscribe()
    }

    fn publish(&self) {
        self.updates.send_if_modified(|last| {
            if last == &self.status {
                return false;
            }
            last.clone_from(&self.status);
            true
        });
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
            .send((self.epoch, command))
            .map_err(|_| "The Live backend stopped.")?;
        self.status.phase = next;
        self.status.problem = None;
        self.publish();
        Ok(())
    }

    pub fn update(&mut self, change: Update) {
        match change {
            Update::Phase(epoch, phase, problem) => {
                if epoch != self.epoch || self.status.phase == Phase::Ending && phase.active() {
                    return;
                }
                self.status.phase = phase;
                self.status.problem = problem.map(str::to_owned);
            }
            Update::Busy(busy) => self.status.backend_busy = busy,
            Update::Offline(why) => {
                self.status.phase = Phase::Offline;
                self.status.backend_busy = false;
                self.status.problem = Some(why.into());
            }
        }
        self.publish();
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
