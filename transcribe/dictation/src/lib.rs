//! Ordered updates for a single dictation. Each capture has its own stream,
//! independent of the conversation journal and its revision numbers.

pub use gruve_events::SegId;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SegmentState {
    /// Still recording. May include provisional text as speech arrives.
    Listening,
    /// Recording closed, waiting for recognition. Still pending at Done means recognition failed.
    Pending,
    /// Recording closed and recognized.
    Text,
    /// A revision, for example after hearing the next segment.
    Corrected,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DictationEvent {
    /// Replace the entire entry for this id. Assign ids in capture order,
    /// even when providers answer out of order. Ranges are half-open, in
    /// 16 kHz samples since capture started, and may overlap. Text is the
    /// current contribution to the transcript, empty while unknown.
    Segment {
        id: SegId,
        from: u64,
        to: u64,
        state: SegmentState,
        text: String,
    },
    /// Exactly once after the last update, including for silent sessions.
    /// This closes the preview. The producer reports recognition and delivery errors separately.
    Done,
}
