//! The wall clock of a conversation: milliseconds on the computer's monotonic clock.

use std::time::{Duration, Instant as SystemInstant};

use rustix::time::{ClockId, clock_gettime};
use tokio::time::{Instant, sleep_until};

/// Reads the system's clock once and then counts with tokio's, so that a test can let ten
/// minutes pass in no time. All of them tell the same time, whenever they were started, also in a
/// test whose time stands still while the computer works.
#[derive(Clone, Copy)]
pub struct Clock {
    started: SystemInstant,
    started_ms: u64,
}

impl Clock {
    pub fn start() -> Clock {
        let now = clock_gettime(ClockId::Monotonic);
        let now = Duration::new(now.tv_sec as u64, now.tv_nsec as u32);
        Clock {
            started: SystemInstant::now(),
            started_ms: now.as_millis() as u64,
        }
    }

    pub fn now_ms(&self) -> u64 {
        let now = Instant::now().into_std();
        let passed = now.saturating_duration_since(self.started);
        let ahead = self.started.saturating_duration_since(now);
        self.started_ms + passed.as_millis() as u64 - ahead.as_millis() as u64
    }

    /// Without a moment to wait for, this never ends.
    pub async fn wait_until(&self, moment_ms: Option<u64>) {
        match moment_ms {
            Some(moment_ms) => {
                let from_start = moment_ms.saturating_sub(self.started_ms);
                let moment = self.started + Duration::from_millis(from_start);
                sleep_until(Instant::from_std(moment)).await;
            }
            None => std::future::pending().await,
        }
    }
}
