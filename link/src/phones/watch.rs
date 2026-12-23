use super::Registry;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use std::io::{self, Read};
use std::net::Shutdown;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// Optional host-owned subscription. Dropping it stops and joins the worker.
/// Keep the registry alive separately. Dropping this guard leaves explicit
/// reload and per-request authorization available.
#[must_use = "keep this guard while serving live sessions"]
pub struct Watcher {
    stop: UnixStream,
    task: Option<JoinHandle<()>>,
}

impl Drop for Watcher {
    fn drop(&mut self) {
        let _ = self.stop.shutdown(Shutdown::Both);
        if let Some(worker) = self.task.take() {
            let _ = worker.join();
        }
    }
}

fn changes(dir: &Path) -> Option<OwnedFd> {
    let fd = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK).ok()?;
    let events = WatchFlags::MOVE
        | WatchFlags::ATTRIB
        | WatchFlags::DELETE
        | WatchFlags::CLOSE_WRITE
        | WatchFlags::DELETE_SELF
        | WatchFlags::MOVE_SELF
        | WatchFlags::ONLYDIR
        | WatchFlags::DONT_FOLLOW;
    inotify::add_watch(&fd, dir, events).ok()?;
    Some(fd)
}

impl Registry {
    /// Watch the containing directory so atomic replacement wakes the
    /// receiver. A 250 ms fallback also covers lost or unsupported watches.
    /// Hosts with their own event loop can call [Self::reload] instead.
    pub fn watch(&self) -> io::Result<Watcher> {
        let dir = self
            .0
            .path
            .as_deref()
            .and_then(Path::parent)
            .ok_or(io::ErrorKind::InvalidInput)?;
        self.watch_with(changes(dir))
    }

    pub(super) fn watch_with(&self, fd: Option<OwnedFd>) -> io::Result<Watcher> {
        let (stop, mut wake) = UnixStream::pair()?;
        let interval = Duration::from_millis(250);
        wake.set_read_timeout(Some(interval))?;
        let registry = Arc::downgrade(&self.0);
        // Recheck after installing the watch to cover changes since open.
        let _ = self.reload();
        let task = thread::Builder::new()
            .name("portal-phones".into())
            .spawn(move || {
                let timeout = Timespec::try_from(interval).expect("short interval");
                let mut events = fd;
                loop {
                    if let Some(fd) = &events {
                        let mut fds = [
                            PollFd::new(&wake, PollFlags::IN),
                            PollFd::new(fd, PollFlags::IN),
                        ];
                        match poll(&mut fds, Some(&timeout)) {
                            Ok(0) | Err(rustix::io::Errno::INTR) => {}
                            Ok(_) if !fds[0].revents().is_empty() => break,
                            Ok(_) => {
                                // The file, rather than individual event names,
                                // determines state. Drain one bounded batch.
                                if !matches!(rustix::io::read(fd,&mut [0_u8;4096]),Ok(n) if n>0) {
                                    events = None;
                                }
                            }
                            Err(_) => events = None,
                        }
                    } else {
                        // Lost or unavailable inotify. The stop socket still
                        // interrupts this fallback immediately on guard drop.
                        match wake.read(&mut [0]) {
                            Err(e)
                                if matches!(
                                    e.kind(),
                                    io::ErrorKind::TimedOut
                                        | io::ErrorKind::WouldBlock
                                        | io::ErrorKind::Interrupted
                                ) => {}
                            _ => break,
                        }
                    }
                    let Some(inner) = registry.upgrade() else {
                        break;
                    };
                    let _ = Registry(inner).reload();
                }
            })?;
        Ok(Watcher {
            stop,
            task: Some(task),
        })
    }
}
