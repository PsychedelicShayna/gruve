//! Exclusive VPCT input sessions and a synchronous host adapter boundary.
//! No commands are executed here. Route only the dedicated input listener.
use super::{CONTROL, Endpoint, Secure, finish};
use crate::Token;
use crate::control::{self, Request, Status};
use crate::phones::{Permit, Registry, Scope};
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const IDLE: Duration = Duration::from_secs(3);
const KEYS: usize = 184; // Append-only Android KeyCatalog and Go portalKeys.

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Press,
    Release,
    Tap,
}

/// A validated logical operation. No Debug implementation as text is private.
pub enum Event<'a> {
    Move {
        x: i16,
        y: i16,
    },
    Button {
        button: u8,
        operation: Operation,
    },
    Key {
        id: u16,
        modifiers: u8,
        operation: Operation,
    },
    Text(&'a str),
    Action(&'a str),
}

#[derive(Debug, PartialEq, Eq)]
pub enum SinkError {
    Busy,
    Failed,
}

/// May include a press or tap whose completion was uncertain. Always
/// release physical keys before modifiers, respecting shared modifiers.
pub struct Holds {
    keys: [Option<u8>; KEYS],
    buttons: [bool; 3],
}

impl Default for Holds {
    fn default() -> Self {
        Self {
            keys: [None; KEYS],
            buttons: [false; 3],
        }
    }
}

impl Holds {
    /// Key ID and original modifier mask, including any extra modifiers
    /// from an interrupted tap on that same logical key.
    pub fn keys(&self) -> impl Iterator<Item = (u16, u8)> + '_ {
        self.keys
            .iter()
            .enumerate()
            .filter_map(|(i, mods)| Some((i as u16 + 1, (*mods)?)))
    }
    pub fn buttons(&self) -> impl Iterator<Item = u8> + '_ {
        self.buttons
            .iter()
            .enumerate()
            .filter_map(|(i, &down)| down.then_some(i as u8 + 1))
    }
}

/// One sink per OPEN. Bound every call, and confirm completion before
/// returning. Maintain actual physical key ownership including transient
/// tap modifiers. Never interpret text or action names as shell commands.
pub trait Sink {
    fn dispatch(&mut self, event: Event<'_>) -> Result<(), SinkError>;
    /// Release-only cleanup, even on uncertain dispatch or unwind. Also
    /// release any transient physical holds invisible to the logical layer.
    /// A busy sink may have done nothing. Never release a physical input
    /// solely on the basis of a logical hold. Track your own ownership.
    fn release(&mut self, holds: &Holds) -> Result<(), SinkError>;
    fn allows_action(&self, _name: &str) -> bool {
        false
    }
    fn healthy(&self) -> bool {
        true
    }
}

/// Admission state for the host. Only Ready permits a new OPEN.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceState {
    #[default]
    Ready,
    Active,
    Stopped,
    /// Release failed or the adapter unwound. Check physical ownership
    /// before constructing a new service. Calling stop preserves this fault.
    ReleaseUnconfirmed,
}

#[derive(Default)]
struct Owner {
    socket: Option<Arc<TcpStream>>,
    state: ServiceState,
}

/// Share one service between all input listeners for the same desktop.
/// Keep the registry watcher alive or drive reloads while sessions run.
pub struct Service {
    registry: Registry,
    shared: Token,
    allow: Box<dyn Fn(SocketAddr) -> bool + Send + Sync>,
    open: Box<dyn Fn() -> Result<Box<dyn Sink>, SinkError> + Send + Sync>,
    owner: Mutex<Owner>,
}

impl Service {
    /// Return a sink only after successful initialization. A factory
    /// returning an error must leave no outstanding physical ownership.
    /// A factory panic latches the service closed.
    pub fn new(
        registry: Registry,
        shared_input: Token,
        allow: impl Fn(SocketAddr) -> bool + Send + Sync + 'static,
        open: impl Fn() -> Result<Box<dyn Sink>, SinkError> + Send + Sync + 'static,
    ) -> Self {
        Self {
            registry,
            shared: shared_input,
            allow: Box::new(allow),
            open: Box::new(open),
            owner: Mutex::default(),
        }
    }
    pub fn state(&self) -> ServiceState {
        self.owner.lock().unwrap().state
    }

    /// Irreversibly stop admission and interrupt any active socket. Join
    /// workers in the host to wait for release-only cleanup to finish.
    pub fn stop(&self) {
        let mut owner = self.owner.lock().unwrap();
        if owner.state != ServiceState::ReleaseUnconfirmed {
            owner.state = ServiceState::Stopped;
        }
        if let Some(socket) = &owner.socket {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }
    fn claim(&self, socket: &TcpStream, permit: &Permit) -> io::Result<Option<Lease<'_>>> {
        let mut owner = self.owner.lock().unwrap();
        if owner.state != ServiceState::Ready {
            return Ok(None);
        }
        let socket = Arc::new(socket.try_clone()?);
        if !permit.interrupt_on_revoke(&socket) {
            return Ok(None);
        }
        owner.socket = Some(socket);
        owner.state = ServiceState::Active;
        Ok(Some(Lease {
            service: self,
            permit: permit.clone(),
            pending_release: false,
        }))
    }
}

struct Lease<'a> {
    service: &'a Service,
    permit: Permit,
    pending_release: bool,
}
impl Lease<'_> {
    fn valid(&self) -> bool {
        self.permit.is_valid() && self.service.state() == ServiceState::Active
    }
}
impl Drop for Lease<'_> {
    fn drop(&mut self) {
        let mut owner = self.service.owner.lock().unwrap();
        // A failed release or an unwinding adapter may still own physical
        // inputs. Only the host can establish a safe replacement service.
        if self.pending_release {
            owner.state = ServiceState::ReleaseUnconfirmed;
        } else if owner.state == ServiceState::Active {
            owner.state = ServiceState::Ready;
        }
        owner.socket = None;
    }
}

fn reply(io: &mut Secure, op: u8, status: Status, message: Option<&str>) -> io::Result<()> {
    let json = message.map(|m| serde_json::json!({"message":m}).to_string());
    let mut buf = Vec::new();
    let body = if status == Status::Success && op == 16 {
        Some(r#"{"idle_timeout_ms":3000,"backend":"x11"}"#)
    } else {
        json.as_deref()
    };
    control::write_reply(&mut buf, op, status, body)?;
    io.sock.deadline = Instant::now() + CONTROL;
    io.write_all(&buf)?;
    io.flush()
}

impl Endpoint {
    /// Handle one blocking input connection. The host limits connections,
    /// provisions the dedicated input token and dispatches workers.
    pub fn serve_input(&self, socket: TcpStream, service: &Service) -> io::Result<()> {
        let peer = socket.peer_addr()?;
        if !(service.allow)(peer)
            || matches!(
                service.state(),
                ServiceState::Stopped | ServiceState::ReleaseUnconfirmed
            )
        {
            return Ok(());
        }
        let mut io = self.accept(socket)?;
        io.sock.deadline = Instant::now() + CONTROL;
        let first = control::read_authorized(&mut io, |field| {
            service
                .registry
                .authorize(Scope::Input, field, &service.shared)
                .map(|permit| (permit, Token(*field)))
        });
        let (op, request, (permit, token)) = match first {
            Ok(open) => open,
            Err(e) => {
                reply(
                    &mut io,
                    e.op,
                    e.status,
                    Some("input authentication/protocol rejected"),
                )?;
                return finish(&mut io);
            }
        };
        if !permit.is_valid() {
            reply(
                &mut io,
                op,
                Status::Auth,
                Some("input authentication/protocol rejected"),
            )?;
        } else if request != Request::Open {
            reply(&mut io, op, Status::NotOpen, Some("open input first"))?;
        } else if let Some(mut lease) = service.claim(&io.sock.socket, &permit)? {
            if !lease.valid() {
                return Ok(());
            }
            // The factory may have initialized the physical adapter when
            // it panics. A returned error, unlike a panic, guarantees
            // the factory left no physical input ownership behind.
            lease.pending_release = true;
            match (service.open)() {
                Ok(sink) => {
                    let mut session = Session {
                        sink,
                        holds: Holds::default(),
                        closed: false,
                    };
                    let mut close_requested = false;
                    let result = session.run(&mut io, &lease, token, &mut close_requested);
                    if let Err(error) = session.close() {
                        if close_requested {
                            let _ = failure(&mut io, 21, SinkError::Failed);
                        }
                        return Err(error);
                    }
                    lease.pending_release = false;
                    result?;
                    if close_requested {
                        reply(&mut io, 21, Status::Success, None)?;
                    }
                }
                Err(error) => {
                    lease.pending_release = false;
                    failure(&mut io, op, error)?;
                }
            }
        } else {
            reply(
                &mut io,
                op,
                Status::Busy,
                Some("input session already active"),
            )?;
        }
        io.sock.deadline = Instant::now() + CONTROL;
        finish(&mut io)
    }
}

// The peer need not wait for a long TEXT request to finish. Check for a
// TCP close without consuming subsequent frames or accepting a new command.
fn connected(socket: &TcpStream) -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let mut fds = [PollFd::new(socket, PollFlags::RDHUP)];
    matches!(poll(&mut fds, Some(&Timespec::default())), Ok(0))
}

fn failure(io: &mut Secure, op: u8, error: SinkError) -> io::Result<()> {
    match error {
        SinkError::Busy => reply(io, op, Status::Busy, Some("desktop busy; input closed")),
        SinkError::Failed => reply(
            io,
            op,
            Status::OperationFailed,
            Some("input operation failed"),
        ),
    }
}

struct Session {
    sink: Box<dyn Sink>,
    holds: Holds,
    closed: bool,
}

impl Drop for Session {
    fn drop(&mut self) {
        // In particular, an adapter panic must still attempt cleanup.
        // A second panic during unwinding would otherwise abort the host.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.close()));
    }
}

impl Session {
    fn close(&mut self) -> io::Result<()> {
        if !std::mem::replace(&mut self.closed, true) {
            self.sink
                .release(&self.holds)
                .map_err(|_| io::Error::other("input release failed"))?;
        }
        Ok(())
    }

    fn run(
        &mut self,
        io: &mut Secure,
        lease: &Lease<'_>,
        token: Token,
        close_requested: &mut bool,
    ) -> io::Result<()> {
        if !lease.valid() {
            return Ok(());
        }
        reply(io, 16, Status::Success, None)?;
        while lease.valid() {
            io.sock.deadline = Instant::now() + IDLE;
            let mut first = [0; 1];
            if io.read_exact(&mut first).is_err() {
                return Ok(());
            }
            let mut reader = first.as_slice().chain(&mut *io);
            let frame =
                control::read_authorized(&mut reader, |field| token.matches(field).then_some(()));
            if !lease.valid() {
                return Ok(());
            }
            let (op, request, ()) = match frame {
                Err(e) => return reply(io, e.op, e.status, Some("input protocol rejected")),
                Ok(frame) => frame,
            };
            if request == Request::Close {
                *close_requested = true;
                return Ok(());
            }
            if !self.sink.healthy() {
                return failure(io, op, SinkError::Failed);
            }
            let text_deadline = match &request {
                Request::Text(text) => {
                    Some(Instant::now() + IDLE + Duration::from_millis(20 * text.len() as u64))
                }
                _ => None,
            };
            let outcome = self.handle(request, || {
                lease.valid()
                    && text_deadline
                        .is_none_or(|until| Instant::now() < until && connected(&io.sock.socket))
            });
            if !lease.valid() {
                return Ok(());
            }
            match outcome {
                Ok(()) => reply(io, op, Status::Success, None)?,
                Err(Reject::UnknownAction) => reply(
                    io,
                    op,
                    Status::Malformed,
                    Some("input action not configured"),
                )?,
                Err(Reject::Invalid(reason)) => {
                    return reply(io, op, Status::Malformed, Some(reason));
                }
                Err(Reject::Sink(error)) => return failure(io, op, error),
                Err(Reject::Revoked) => return Ok(()),
            }
        }
        Ok(())
    }
}

mod events;
use events::Reject;

#[cfg(test)]
mod tests;

pub mod guard;
