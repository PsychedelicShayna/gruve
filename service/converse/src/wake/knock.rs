//! A result that arrives in the middle of an unrelated conversation must
//! not turn its next sentence into an order. Let the person call us back.

use super::LONG_MS;
use gruve_events::EarState;

const PAUSE_MS: u64 = 1_500;
const MAX_MS: u64 = 20_000;

pub(super) enum Knock {
    Waiting { after: u64, by: u64 },
    Notified { until: u64 },
}

impl Knock {
    pub fn new(now: u64) -> Self {
        Self::Waiting {
            after: now + PAUSE_MS,
            by: now + MAX_MS,
        }
    }

    pub fn showing(&self) -> (EarState, Option<u64>) {
        match self {
            Self::Waiting { by, .. } => (EarState::Knocking, Some(*by)),
            Self::Notified { until } => (EarState::Knocked, Some(*until)),
        }
    }

    /// Return true exactly once, when the quiet attention sound is due.
    pub fn tick(slot: &mut Option<Self>, now: u64, talking: bool) -> bool {
        match slot {
            Some(Self::Waiting { after, by }) => {
                if talking {
                    *after = now + PAUSE_MS;
                }
                if now >= *by || now >= *after {
                    *slot = Some(Self::Notified {
                        until: now + LONG_MS,
                    });
                    return true;
                }
            }
            Some(Self::Notified { until }) if now >= *until => *slot = None,
            _ => {}
        }
        false
    }
}
