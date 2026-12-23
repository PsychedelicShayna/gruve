//! Host-driven UDP delivery into the FIFO of a PipeWire module-pipe-source.
//! The host owns the module, its demand monitor, sockets and reconnect timer.
use super::{AudioError, MAX_PCM, SenderGate, Sessions};
use rustix::fs::{Mode, OFlags, open};
use rustix::io::ioctl_fionread;
use std::fs::File;
use std::io::{self, Write};
use std::net::SocketAddr;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::Path;
use std::time::{Duration, Instant};

/// All calls run on the receive path and must be nonblocking. Return
/// WouldBlock for a full pipe. Never queue frames for later playback here.
pub trait PcmOutput {
    fn demanded(&self) -> io::Result<bool>;
    fn queued_bytes(&self) -> io::Result<u64>;
    /// A latency drop skips the write that would normally expose a disconnect.
    fn check_reader(&self) -> io::Result<()> {
        Ok(())
    }
    fn write_frame(&mut self, pcm: &[u8]) -> io::Result<()>;
}

/// One already provisioned PipeWire source. The callback reads cached node
/// state. Missing nodes and monitor failures must return Err, never Ok(false).
pub struct PipeWireFifo<D> {
    file: File,
    demand: D,
}

impl<D: Fn() -> io::Result<bool>> PipeWireFifo<D> {
    /// One attempt, with no sleeps. Use only a path in the service account's
    /// private runtime directory. Retry missing readers from the host timer.
    pub fn open(path: &Path, demand: D) -> io::Result<Self> {
        if !path.is_absolute() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let before = path.symlink_metadata()?;
        if !before.file_type().is_fifo() || before.uid() != rustix::process::geteuid().as_raw() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let flags =
            OFlags::WRONLY | OFlags::NONBLOCK | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NOCTTY;
        let file = File::from(open(path, flags, Mode::empty())?);
        let after = file.metadata()?;
        if !after.file_type().is_fifo()
            || after.uid() != before.uid()
            || after.dev() != before.dev()
            || after.ino() != before.ino()
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(Self { file, demand })
    }
}

impl<D: Fn() -> io::Result<bool>> PcmOutput for PipeWireFifo<D> {
    fn demanded(&self) -> io::Result<bool> {
        (self.demand)()
    }
    fn queued_bytes(&self) -> io::Result<u64> {
        retry_interrupted(|| Ok(ioctl_fionread(&self.file)?))
    }
    fn check_reader(&self) -> io::Result<()> {
        use rustix::event::{PollFd, PollFlags, Timespec, poll};
        // No requested events. Linux still reports errors and hangups.
        let mut fds = [PollFd::new(&self.file, PollFlags::empty())];
        match poll(&mut fds, Some(&Timespec::default())) {
            Ok(0) | Err(rustix::io::Errno::INTR) => Ok(()),
            Ok(_)
                if fds[0]
                    .revents()
                    .intersects(PollFlags::ERR | PollFlags::HUP | PollFlags::NVAL) =>
            {
                Err(io::ErrorKind::BrokenPipe.into())
            }
            Ok(_) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
    fn write_frame(&mut self, pcm: &[u8]) -> io::Result<()> {
        // A frame is smaller than Linux PIPE_BUF. One nonblocking write
        // preserves frame boundaries even when the pipe is nearly full.
        if pcm.is_empty() || pcm.len() > MAX_PCM || !pcm.len().is_multiple_of(2) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let n = retry_interrupted(|| self.file.write(pcm))?;
        if n != pcm.len() {
            return Err(io::ErrorKind::WriteZero.into());
        }
        Ok(())
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Delivery {
    Rejected(AudioError),
    Late,
    /// A competing sender or a revoked phone.
    Skipped,
    Idle,
    Dropped,
    Written {
        sequence: u32,
        bytes: usize,
    },
}

/// Keep one per UDP source, including across FIFO reconnects. A sink can
/// be replaced independently of the active grants and foreground sender.
pub struct Receiver<'a> {
    sessions: &'a Sessions,
    gate: SenderGate,
    max_bytes: u64,
}

impl<'a> Receiver<'a> {
    pub fn new(sessions: &'a Sessions, max_buffer: Duration) -> io::Result<Self> {
        if !(Duration::from_millis(20)..=Duration::from_secs(2)).contains(&max_buffer) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let bytes_per_sec = 2 * u64::from(sessions.rate) * u64::from(sessions.channels);
        let max_bytes = bytes_per_sec * max_buffer.as_nanos() as u64 / 1_000_000_000;
        Ok(Self {
            sessions,
            gate: SenderGate::default(),
            max_bytes,
        })
    }

    /// Pass the exact datagram length. Read into at least MAX_PACKET + 1
    /// bytes so oversized datagrams cannot be truncated into valid ones.
    /// A sink error consumes the frame. Never retry it on a later connection.
    pub fn receive(
        &mut self,
        peer: SocketAddr,
        packet: &mut [u8],
        now: Instant,
        output: &mut dyn PcmOutput,
    ) -> io::Result<Delivery> {
        self.receive_observed(peer, packet, now, output, |_, _, _| {})
    }

    /// Call the host's nonblocking receipt observer before demand and latency
    /// checks, even on a later sink error. Never persist the borrowed audio.
    pub fn receive_observed(
        &mut self,
        peer: SocketAddr,
        packet: &mut [u8],
        now: Instant,
        output: &mut dyn PcmOutput,
        accepted: impl FnOnce(SocketAddr, u32, &[u8]),
    ) -> io::Result<Delivery> {
        let frame = match self.sessions.open(peer.ip(), packet, now) {
            Ok(frame) => frame,
            Err(error) => return Ok(Delivery::Rejected(error)),
        };
        if frame.is_late() {
            return Ok(Delivery::Late);
        }
        if !self.gate.admit(peer, &frame, now) {
            return Ok(Delivery::Skipped);
        }
        let Some(pcm) = frame.pcm() else {
            return Ok(Delivery::Skipped);
        };
        accepted(
            SocketAddr::new(frame.source, peer.port()),
            frame.sequence(),
            pcm,
        );
        // Reserve BrokenPipe for the writer so a dead demand monitor
        // cannot trigger a pointless FIFO reconnect loop.
        if !output.demanded().map_err(|error| {
            if error.kind() == io::ErrorKind::BrokenPipe {
                io::Error::other(error)
            } else {
                error
            }
        })? {
            return Ok(Delivery::Idle);
        }
        let queued = match output.queued_bytes() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {
                return Ok(Delivery::Dropped);
            }
            other => other?,
        };
        if queued.saturating_add(frame.data.len() as u64) > self.max_bytes {
            output.check_reader()?;
            return Ok(Delivery::Dropped);
        }
        // The monitor and FIFO calls may race a registry refresh.
        let Some(pcm) = frame.pcm() else {
            return Ok(Delivery::Skipped);
        };
        match output.write_frame(pcm) {
            Ok(()) => Ok(Delivery::Written {
                sequence: frame.sequence(),
                bytes: pcm.len(),
            }),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                Ok(Delivery::Dropped)
            }
            Err(e) => Err(e),
        }
    }
}

// Retry a zero-progress syscall once. Repeated signals drop the frame
// instead of stalling the receive loop or tearing down a healthy FIFO.
fn retry_interrupted<T>(mut call: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    match call() {
        Err(error) if error.kind() == io::ErrorKind::Interrupted => call(),
        other => other,
    }
}

#[cfg(test)]
#[test]
fn interruption_retry_is_bounded() {
    let mut attempts = 0;
    let result = retry_interrupted(|| {
        attempts += 1;
        if attempts == 1 {
            Err(io::ErrorKind::Interrupted.into())
        } else {
            Ok(42)
        }
    });
    assert_eq!(result.unwrap(), 42);
    let _: io::Result<()> = retry_interrupted(|| {
        attempts += 1;
        Err(io::ErrorKind::Interrupted.into())
    });
    assert_eq!(attempts, 4);
}
