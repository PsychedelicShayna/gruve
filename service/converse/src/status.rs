//! What the service knows about itself, for the commands `status` and `kept`.

use gruve_events::Snapshot;
use serde::{Deserialize, Serialize};

use crate::earlier::EarlierOrder;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub snapshot: Snapshot,
    /// The disk refused something of the newest order.
    pub is_disk_failing: bool,
    /// Not carried out before the last start.
    pub earlier: Vec<EarlierOrder>,
}
