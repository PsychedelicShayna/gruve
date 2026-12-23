//! The wall clock of a conversation: milliseconds on the computer's monotonic clock.

use std::time::Duration;

use rustix::time::{ClockId, clock_gettime};
use tokio::time::{Instant, sleep_until};

/// Reads the system's clock once and then counts with tokio's, so that a test can let ten
/// minutes pass in no time.
#[derive(Clone, Copy)]
pub struct Clock {
    started: Instant,
    started_ms: u64,
}

impl Clock {
    pub fn start() -> Clock {
        let now = clock_gettime(ClockId::Monotonic);
        let now = Duration::new(now.tv_sec as u64, now.tv_nsec as u32);
        Clock {
            started: Instant::now(),
            started_ms: now.as_millis() as u64,
        }
    }

    pub fn now_ms(&self) -> u64 {
        self.started_ms + self.started.elapsed().as_millis() as u64
    }

    /// Without a moment to wait for, this never ends.
    pub async fn wait_until(&self, moment_ms: Option<u64>) {
        match moment_ms {
            Some(moment_ms) => {
                let from_start = moment_ms.saturating_sub(self.started_ms);
                sleep_until(self.started + Duration::from_millis(from_start)).await;
            }
            None => std::future::pending().await,
        }
    }
}
