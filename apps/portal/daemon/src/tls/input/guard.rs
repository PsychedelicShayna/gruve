//! Optional host-local ownership boundary. The receiver uses GuardClient.
//! A separate, surviving process owns the real sink and runs serve().
//! Only use a fresh, private UnixStream::pair() per OPEN. No network listener.
use super::{Event, Holds, Operation, Reject, Request, Session, Sink, SinkError, control};
use std::cell::Cell;
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

const MAX_BODY: usize = 64;
const ACK: Duration = Duration::from_secs(2);
const LEASE: Duration = Duration::from_secs(7);

#[derive(Clone, Copy, PartialEq)]
enum State {
    Active,
    Released,
    Uncertain,
}

/// No phone token crosses this socket. Both processes must enforce the
/// same named-action allow-list. Never retry an unacknowledged operation.
pub struct GuardClient {
    socket: UnixStream,
    allows: Box<dyn Fn(&str) -> bool>,
    last: Cell<Instant>,
    state: Cell<State>,
}

impl GuardClient {
    pub fn connect(
        socket: UnixStream,
        allows: impl Fn(&str) -> bool + 'static,
    ) -> Result<Self, SinkError> {
        socket
            .set_write_timeout(Some(ACK))
            .map_err(|_| SinkError::Failed)?;
        let client = Self {
            socket,
            allows: Box::new(allows),
            last: Cell::new(Instant::now()),
            state: Cell::new(State::Active),
        };
        client.exchange(20, &[])?;
        Ok(client)
    }

    // One in-flight command. Event bodies use the existing VPCT encodings.
    fn exchange(&self, op: u8, body: &[u8]) -> Result<(), SinkError> {
        if self.state.get() != State::Active || body.len() > MAX_BODY {
            return Err(SinkError::Failed);
        }
        let mut packet = [0; MAX_BODY + 2];
        packet[0] = op;
        packet[1] = body.len() as u8;
        packet[2..2 + body.len()].copy_from_slice(body);
        let mut socket = &self.socket;
        let mut ack = [0; 1];
        let response = socket.write_all(&packet[..body.len() + 2]).and_then(|_| {
            CommandReader {
                socket: &self.socket,
                until: Instant::now() + ACK,
            }
            .read_exact(&mut ack)
        });
        match (response, ack[0]) {
            (Ok(()), 0) => {
                if op == 21 {
                    self.state.set(State::Released);
                }
                self.last.set(Instant::now());
                Ok(())
            }
            (Ok(()), status @ (5 | 7)) if op != 21 => {
                // The owner acknowledges dispatch failures only after cleanup.
                self.state.set(State::Released);
                Err(if status == 7 {
                    SinkError::Busy
                } else {
                    SinkError::Failed
                })
            }
            _ => {
                self.state.set(State::Uncertain);
                let _ = self.socket.shutdown(Shutdown::Both);
                Err(SinkError::Failed)
            }
        }
    }
}

impl Sink for GuardClient {
    fn dispatch(&mut self, event: Event<'_>) -> Result<(), SinkError> {
        use Operation::*;
        match event {
            Event::Move { x, y } => {
                let [a, b] = x.to_be_bytes();
                let [c, d] = y.to_be_bytes();
                self.exchange(17, &[a, b, c, d])
            }
            Event::Button { button, operation } => self.exchange(
                18,
                &[
                    button,
                    match operation {
                        Release => 0,
                        Press => 1,
                        Tap => 2,
                    },
                ],
            ),
            Event::Key {
                id,
                modifiers,
                operation,
            } => {
                let [a, b] = id.to_be_bytes();
                self.exchange(
                    19,
                    &[
                        a,
                        b,
                        modifiers,
                        match operation {
                            Tap => 0,
                            Press => 1,
                            Release => 2,
                        },
                    ],
                )
            }
            Event::Text(text) => self.exchange(22, text.as_bytes()),
            Event::Action(name) if self.allows_action(name) => self.exchange(23, name.as_bytes()),
            Event::Action(_) => Err(SinkError::Failed),
        }
    }
    fn allows_action(&self, name: &str) -> bool {
        (self.allows)(name)
    }
    fn healthy(&self) -> bool {
        self.state.get() == State::Active
            && (self.last.get().elapsed() < Duration::from_secs(1)
                || self.exchange(20, &[]).is_ok())
    }
    fn release(&mut self, _: &Holds) -> Result<(), SinkError> {
        match self.state.get() {
            State::Released => Ok(()),
            State::Uncertain => Err(SinkError::Failed),
            State::Active => self.exchange(21, &[]),
        }
    }
}

// Share one lease across all fragments and interrupted reads. Restarting
// the full timeout on every signal can otherwise keep stale holds alive.
struct CommandReader<'a> {
    socket: &'a UnixStream,
    until: Instant,
}

impl Read for CommandReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.socket.set_read_timeout(Some(left))?;
        self.socket.read(buf)
    }
}

/// Run in a host-supervised process that outlives the receiver. The sink
/// must use bounded calls. EOF, timeout, malformed input and dispatch failure
/// all run release before returning. An Err requires host reconciliation.
pub fn serve(mut socket: UnixStream, sink: Box<dyn Sink>) -> io::Result<()> {
    let mut session = Session {
        sink,
        holds: Holds::default(),
        closed: false,
    };
    socket.set_write_timeout(Some(ACK))?;
    loop {
        let mut header = [0; 2];
        let mut reader = CommandReader {
            socket: &socket,
            until: Instant::now() + LEASE,
        };
        loop {
            match reader.read(&mut header[..1]) {
                Ok(0) => return session.close(),
                Ok(_) => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        reader.read_exact(&mut header[1..])?;
        let [op, len] = header;
        if !(17..=23).contains(&op) || len as usize > MAX_BODY {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let request = control::read_body(&mut reader, op, len as usize)
            .map_err(|_| io::ErrorKind::InvalidData)?;
        if request == Request::Close {
            session.close()?;
            return socket.write_all(&[0]);
        }
        if let Request::Text(text) = &request
            && text.chars().count() > 4
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if !session.sink.healthy() {
            session.close()?;
            return socket.write_all(&[5]);
        }
        if let Err(error) = session.handle(request, || true) {
            let status = if matches!(error, Reject::Sink(SinkError::Busy)) {
                7
            } else {
                5
            };
            session.close()?;
            return socket.write_all(&[status]);
        }
        socket.write_all(&[0])?;
    }
}

#[cfg(test)]
#[test]
fn incomplete_command_cannot_extend_its_lease() {
    let (mut client, owner) = UnixStream::pair().unwrap();
    client.write_all(&[19, 4]).unwrap();
    let mut reader = CommandReader {
        socket: &owner,
        until: Instant::now() + LEASE,
    };
    reader.read_exact(&mut [0]).unwrap();
    reader.until = Instant::now();
    assert_eq!(
        reader.read(&mut [0]).unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );
}
