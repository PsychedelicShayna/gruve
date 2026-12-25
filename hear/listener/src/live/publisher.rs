//! Writes the listener's events, one JSON line each, in the format that all of GRUVE's parts share.
//!
//! Writing happens on a thread of its own. If nobody reads, the microphone can still be closed.

use std::{
    io::Write,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use anyhow::{Result, bail};
use gruve_events::{Envelope, Event, VERSION};

/// About a minute and a half of speech.
const MOST_UNREAD_EVENTS: usize = 1_024;
const LONGEST_FAREWELL: Duration = Duration::from_secs(5);

pub struct Publisher {
    newest_sample: AtomicU64,
    last_seq: Mutex<u64>,
    lines: SyncSender<Vec<u8>>,
    failed: Arc<AtomicBool>,
    reader_is_gone: Box<dyn Fn() -> bool + Send + Sync>,
}

impl Publisher {
    pub fn start(
        mut writer: impl Write + Send + 'static,
        reader_is_gone: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Result<(Arc<Self>, Writing)> {
        let (lines, unwritten) = mpsc::sync_channel::<Vec<u8>>(MOST_UNREAD_EVENTS);
        let failed = Arc::new(AtomicBool::new(false));
        let write_failed = Arc::clone(&failed);
        let thread = thread::Builder::new()
            .name("write-events".into())
            .spawn(move || {
                for line in unwritten {
                    let written = writer.write_all(&line).and_then(|()| writer.flush());
                    if written.is_err() {
                        write_failed.store(true, Ordering::Relaxed);
                        break;
                    }
                }
            })?;
        let publisher = Self {
            newest_sample: AtomicU64::new(0),
            last_seq: Mutex::new(0),
            lines,
            failed: Arc::clone(&failed),
            reader_is_gone: Box::new(reader_is_gone),
        };
        Ok((Arc::new(publisher), Writing { thread, failed }))
    }

    pub fn set_newest_sample(&self, sample: u64) {
        self.newest_sample.store(sample, Ordering::Relaxed);
    }

    /// Returns the number of the event, so that a later one can name it as its cause. It never
    /// waits for the reader.
    pub fn publish(&self, event: Event, cause: Option<u64>) -> Result<u64> {
        let mut last_seq = self.last_seq.lock().unwrap_or_else(|e| e.into_inner());
        *last_seq += 1;
        let envelope = Envelope {
            v: VERSION,
            seq: *last_seq,
            mono_ms: monotonic_ms(),
            audio: self.newest_sample.load(Ordering::Relaxed),
            cause,
            event,
        };
        let mut line = serde_json::to_vec(&envelope)?;
        line.push(b'\n');
        if self.lines.try_send(line).is_err() {
            self.failed.store(true, Ordering::Relaxed);
        }
        self.check()?;
        Ok(*last_seq)
    }

    /// Fails once an event could not be delivered, on whichever thread that was, or once nobody is
    /// there to read the next one.
    pub fn check(&self) -> Result<()> {
        if (self.reader_is_gone)() {
            self.failed.store(true, Ordering::Relaxed);
        }
        check(&self.failed)
    }
}

fn check(failed: &AtomicBool) -> Result<()> {
    if failed.load(Ordering::Relaxed) {
        bail!("nobody reads the events any more");
    }
    Ok(())
}

pub struct Writing {
    thread: JoinHandle<()>,
    failed: Arc<AtomicBool>,
}

impl Writing {
    /// Waits for the last events to be written, after the publisher is gone.
    pub fn finish(self) -> Result<()> {
        let started = Instant::now();
        while !self.thread.is_finished() {
            if started.elapsed() > LONGEST_FAREWELL {
                bail!("nobody reads the last events");
            }
            thread::sleep(Duration::from_millis(5));
        }
        check(&self.failed)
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

#[cfg(test)]
mod tests {
    use std::io;

    use gruve_events::Problem;

    use super::{super::is_gone, *};

    const EVENT: Event = Event::MicDown {
        why: Problem::NoMicrophone,
    };

    /// Writes nothing until the test lets go of the other end.
    struct Stuck(mpsc::Receiver<()>);

    impl Write for Stuck {
        fn write(&mut self, line: &[u8]) -> io::Result<usize> {
            let _ = self.0.recv();
            Ok(line.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    struct Gone;

    impl Write for Gone {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_reader_that_stops_reading_is_an_error_and_not_a_wait() {
        let (_reader, reads) = mpsc::channel();
        let (publisher, _writing) = Publisher::start(Stuck(reads), || false).unwrap();
        // One is stuck in the writer, and the rest fill the queue.
        while publisher.publish(EVENT, None).is_ok() {}
        assert!(publisher.check().is_err());
    }

    #[test]
    fn a_reader_that_leaves_is_noticed_without_an_event() {
        let (reader, writer) = io::pipe().unwrap();
        let same_pipe = writer.try_clone().unwrap();
        let (publisher, _writing) = Publisher::start(writer, move || is_gone(&same_pipe)).unwrap();
        assert!(publisher.check().is_ok());
        drop(reader);
        assert!(publisher.check().is_err());
    }

    #[test]
    fn a_last_event_that_was_not_written_is_an_error() {
        let (publisher, writing) = Publisher::start(Gone, || false).unwrap();
        // Whether this already fails depends on how fast the writer is.
        let _ = publisher.publish(EVENT, None);
        drop(publisher);
        assert!(writing.finish().is_err());
    }
}
