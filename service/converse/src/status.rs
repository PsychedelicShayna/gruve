//! What the service knows about itself, for the commands `status` and `kept`.

use gruve_events::Snapshot;
use serde::{Deserialize, Serialize};

use crate::earlier::EarlierOrder;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub snapshot: Snapshot,
    /// How to address the assistant, or why hands-free listening is paused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listening: Option<String>,
    /// Both the local recogniser and microphone are available.
    #[serde(default)]
    pub listener_ready: bool,
    /// Hands-free control has shut the microphone while the login session is unavailable.
    #[serde(default)]
    pub wake_paused: bool,
    /// Something more will happen by itself, for example an answer, or giving up on it.
    pub is_waiting: bool,
    /// The disk refused something of the newest order.
    pub is_disk_failing: bool,
    /// Not carried out before the last start.
    pub earlier: Vec<EarlierOrder>,
}
