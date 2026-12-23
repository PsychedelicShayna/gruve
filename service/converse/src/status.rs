//! What the service knows about itself, for the commands `status` and `kept`.

use gruve_events::Snapshot;
use serde::{Deserialize, Serialize};

use crate::earlier::EarlierOrder;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub snapshot: Snapshot,
    /// The assistant is in the middle of a turn that still counts.
    pub is_turn_open: bool,
    /// The disk refused something of the newest order.
    pub is_disk_failing: bool,
    /// Not carried out before the last start.
    pub earlier: Vec<EarlierOrder>,
}

impl Status {
    /// Whether nothing more will happen without the person.
    pub fn is_at_rest(&self) -> bool {
        let is_waiting_for_them = self.snapshot.held.is_some();
        self.snapshot.utterances.is_empty()
            && !self.is_turn_open
            && (!self.snapshot.run_open || is_waiting_for_them)
    }
}
