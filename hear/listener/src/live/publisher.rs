//! Writes the listener's events, one JSON line each, in the format that all of GRUVE's parts share.

use std::{
    io::Write,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use anyhow::{Context, Result};
use gruve_events::{Envelope, Event, VERSION};

pub struct Publisher {
    newest_sample: AtomicU64,
    output: Mutex<Output>,
}

struct Output {
    last_seq: u64,
    writer: Box<dyn Write + Send>,
}

impl Publisher {
    pub fn new(writer: impl Write + Send + 'static) -> Self {
        Self {
            newest_sample: AtomicU64::new(0),
            output: Mutex::new(Output {
                last_seq: 0,
                writer: Box::new(writer),
            }),
        }
    }

    pub fn set_newest_sample(&self, sample: u64) {
        self.newest_sample.store(sample, Ordering::Relaxed);
    }

    /// Returns the number of the event, so that a later one can name it as its cause.
    pub fn publish(&self, event: Event, cause: Option<u64>) -> Result<u64> {
        let mut output = self.output.lock().unwrap_or_else(|e| e.into_inner());
        let seq = output.last_seq + 1;
        let envelope = Envelope {
            v: VERSION,
            seq,
            mono_ms: monotonic_ms(),
            audio: self.newest_sample.load(Ordering::Relaxed),
            cause,
            event,
        };
        let mut line = serde_json::to_vec(&envelope)?;
        line.push(b'\n');
        output
            .writer
            .write_all(&line)
            .and_then(|()| output.writer.flush())
            .context("nobody reads the events any more")?;
        output.last_seq = seq;
        Ok(seq)
    }
}

/// The clock of `mono_ms`, the same for every program on this computer.
fn monotonic_ms() -> u64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a valid place to write one timespec to.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    now.tv_sec as u64 * 1_000 + now.tv_nsec as u64 / 1_000_000
}
