use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

use anyhow::Result;
use signal_hook::{
    consts::signal::{SIGINT, SIGTERM, SIGUSR1},
    iterator::Signals,
};

#[derive(Clone, Default)]
pub struct SignalsState {
    stop: Arc<AtomicBool>,
    muted: Arc<AtomicBool>,
}

impl SignalsState {
    pub fn install() -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let muted = Arc::new(AtomicBool::new(false));
        let mut signals = Signals::new([SIGUSR1, SIGINT, SIGTERM])?;
        let stop_for_thread = Arc::clone(&stop);
        let muted_for_thread = Arc::clone(&muted);
        thread::spawn(move || {
            for signal in signals.forever() {
                match signal {
                    SIGUSR1 => {
                        let now = !muted_for_thread.load(Ordering::SeqCst);
                        muted_for_thread.store(now, Ordering::SeqCst);
                        eprintln!("gruve-listen: {}", if now { "muted" } else { "unmuted" });
                    }
                    SIGINT | SIGTERM => {
                        stop_for_thread.store(true, Ordering::SeqCst);
                        break;
                    }
                    _ => {}
                }
            }
        });
        Ok(Self { stop, muted })
    }

    /// Its own stop, but muted together with `other`.
    pub fn muted_with(&self, other: &Self) -> Self {
        Self {
            stop: Arc::clone(&self.stop),
            muted: Arc::clone(&other.muted),
        }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    #[cfg(test)]
    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::SeqCst);
    }

    pub fn should_stop(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    pub fn is_muted(&self) -> bool {
        self.muted.load(Ordering::SeqCst)
    }
}
