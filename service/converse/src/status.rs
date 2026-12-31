//! What the service knows about itself, for the commands `status` and `kept`.

use gruve_events::Snapshot;
use serde::{Deserialize, Serialize};

use crate::earlier::EarlierOrder;

/// The conversation that both assistants are in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OpenConversation {
    pub id: u32,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub snapshot: Snapshot,
    /// Absent until an assistant has a session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<OpenConversation>,
    /// A separate session. Never include the words of the call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live: Option<crate::LiveStatus>,
    /// How to address the assistant, or why hands-free listening is paused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listening: Option<String>,
    /// Both the local recogniser and microphone are available.
    #[serde(default)]
    pub listener_ready: bool,
    /// Hands-free control has shut the microphone while the login session is unavailable.
    #[serde(default)]
    pub wake_paused: bool,
    /// True only after the exclusive desktop shortcut has been acquired.
    #[serde(default)]
    pub hush_key: bool,
    #[serde(default)]
    pub contextual_replies: bool,
    #[serde(default)]
    pub assistant_names: Vec<String>,
    #[serde(default)]
    pub dictation_name: Option<String>,
    #[serde(default)]
    pub voice_submit: bool,
    #[serde(default)]
    pub phone_during_playback: bool,
    #[serde(default)]
    pub verified_phone: bool,
    /// Something more will happen by itself, for example an answer, or giving up on it.
    pub is_waiting: bool,
    /// The disk refused something of the newest order.
    pub is_disk_failing: bool,
    /// Not carried out before the last start.
    pub earlier: Vec<EarlierOrder>,
}
