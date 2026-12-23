//! Blocking, host-dispatched control and pairing connections. The host
//! owns listeners, admission limits, certificate provisioning and shutdown.
//! Clients must pin the server SPKI before sending any application bytes.

use crate::audio::{AudioError, Sessions};
use crate::control::{self, Request, Status};
use crate::{
    Token, clipboard,
    phones::{Registry, Scope},
};
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use serde_json::{Map, Value};
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

const HANDSHAKE: Duration = Duration::from_secs(4);
const CONTROL: Duration = Duration::from_secs(2);

/// Supply a validated certificate chain and private key. Check the key's
/// origin, permissions and certificate dates in the host before constructing.
#[derive(Clone)]
pub struct Endpoint(Arc<ServerConfig>);

impl Endpoint {
    pub fn new(
        mut provider: rustls::crypto::CryptoProvider,
        chain: Vec<CertificateDer<'static>>,
        key: PrivateKeyDer<'static>,
    ) -> Result<Self, rustls::Error> {
        use rustls::CipherSuite::*;
        provider.cipher_suites.retain(|suite| {
            matches!(
                suite.suite(),
                TLS13_AES_128_GCM_SHA256
                    | TLS13_AES_256_GCM_SHA384
                    | TLS13_CHACHA20_POLY1305_SHA256
                    | TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256
                    | TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384
            )
        });
        let mut tls = ServerConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()?
            .with_no_client_auth()
            .with_single_cert(chain, key)?;
        tls.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});
        tls.send_tls13_tickets = 0;
        Ok(Self(Arc::new(tls)))
    }

    fn accept(&self, socket: TcpStream) -> io::Result<Secure> {
        socket.set_nonblocking(false)?;
        socket.set_nodelay(true)?;
        let mut io = Timed {
            socket,
            deadline: Instant::now() + HANDSHAKE,
        };
        let mut tls = ServerConnection::new(Arc::clone(&self.0)).map_err(io::Error::other)?;
        while tls.is_handshaking() {
            tls.complete_io(&mut io)?;
        }
        Ok(StreamOwned::new(tls, io))
    }

    /// Serve a single request from the audio control listener. Health is
    /// optional. Audio grants, clipboard effects and input are unavailable
    /// in this migration step. Never pass an input token here.
    pub fn serve_control(
        &self,
        socket: TcpStream,
        registry: &Registry,
        shared_audio: &Token,
        health: Option<&dyn Fn(HealthQuery) -> Map<String, Value>>,
    ) -> io::Result<()> {
        self.control(socket, registry, shared_audio, health, None, None)
    }

    /// Enable VPCT audio grants for this source. The same sessions table
    /// must back the source's UDP receive loop. No input credentials here.
    pub fn serve_control_with_audio(
        &self,
        socket: TcpStream,
        registry: &Registry,
        shared_audio: &Token,
        health: Option<&dyn Fn(HealthQuery) -> Map<String, Value>>,
        sessions: &Sessions,
    ) -> io::Result<()> {
        self.control(socket, registry, shared_audio, health, Some(sessions), None)
    }

    /// Enable VPCL on the audio control port. Supply the same per-desktop
    /// service on every listener. VPCT audio grants remain optional.
    pub fn serve_control_with_clipboard(
        &self,
        socket: TcpStream,
        registry: &Registry,
        shared_audio: &Token,
        health: Option<&dyn Fn(HealthQuery) -> Map<String, Value>>,
        sessions: Option<&Sessions>,
        clipboard: &clipboard::Service,
    ) -> io::Result<()> {
        self.control(
            socket,
            registry,
            shared_audio,
            health,
            sessions,
            Some(clipboard),
        )
    }

    fn control(
        &self,
        socket: TcpStream,
        registry: &Registry,
        shared_audio: &Token,
        health: Option<&dyn Fn(HealthQuery) -> Map<String, Value>>,
        sessions: Option<&Sessions>,
        service: Option<&clipboard::Service>,
    ) -> io::Result<()> {
        let peer = socket.peer_addr()?;
        let mut stream = self.accept(socket)?;
        stream.sock.deadline = Instant::now() + CONTROL;
        let mut magic = [0; 4];
        stream.read_exact(&mut magic)?;
        let authorize = |field: &[u8; 32]| registry.authorize(Scope::Audio, field, shared_audio);
        if &magic == b"VPCL" {
            stream.sock.deadline = Instant::now() + Duration::from_secs(10);
        }
        let mut reader = magic.as_slice().chain(&mut stream);
        let mut reply = Zeroizing::new(Vec::new());
        if &magic == b"VPCT" {
            let result = control::read_authorized(&mut reader, authorize);
            let decoded = result.is_ok();
            let (op, status, body) = match result {
                Err(rejected) => (rejected.op, rejected.status, None),
                Ok((op, request, permit)) => {
                    let (status, body) = match request {
                        _ if !permit.is_valid() => (Status::Auth, None),
                        Request::Health {
                            port,
                            sequence,
                            levels,
                        } => match health {
                            None => (Status::Disabled, None),
                            Some(snapshot) => {
                                let json = Value::Object(snapshot(HealthQuery {
                                    peer,
                                    port,
                                    sequence,
                                    levels,
                                }))
                                .to_string();
                                (Status::Success, Some(Zeroizing::new(json)))
                            }
                        },
                        Request::Audio => match sessions {
                            None => (Status::Disabled, None),
                            Some(table) => match table.grant(peer.ip(), &permit, Instant::now()) {
                                Ok(grant) => (Status::Success, Some(grant.body())),
                                Err(AudioError::Unauthorized) => (Status::Auth, None),
                                Err(_) => (Status::Busy, None),
                            },
                        },
                        _ => (Status::Unsupported, None),
                    };
                    if permit.is_valid() {
                        (op, status, body)
                    } else {
                        (op, Status::Auth, None)
                    }
                }
            };
            // Fixed messages only. Never reflect request bytes, credentials
            // or details of a registry failure into a protocol response.
            let diagnostic = match (&status, op) {
                (Status::Success, _) => None,
                (Status::Busy, 2) => Some(r#"{"message":"audio session unavailable"}"#),
                (Status::Disabled, 2) => Some(r#"{"message":"audio disabled"}"#),
                (Status::Disabled, _) => Some(r#"{"message":"health disabled"}"#),
                (Status::Unsupported, 16..=23) if decoded => {
                    Some(r#"{"message":"input requires its separate listener"}"#)
                }
                _ => Some(r#"{"message":"health authentication/protocol rejected"}"#),
            };
            control::write_reply(
                &mut *reply,
                op,
                status,
                body.as_deref().map(String::as_str).or(diagnostic),
            )?;
        } else {
            let status = match clipboard::read_authorized(&mut reader, authorize, service.is_some())
            {
                Err(rejection) => clipboard::Reply::Rejected(rejection),
                Ok((request, permit)) => match service {
                    Some(service) => service.apply(&permit, request),
                    None => clipboard::Reply::Rejected(clipboard::Rejection::Disabled),
                },
            };
            clipboard::write_reply(&mut *reply, status)?;
            stream.sock.deadline = Instant::now() + Duration::from_secs(5);
        }
        stream.write_all(&reply)?;
        finish(&mut stream)
    }
}

pub struct HealthQuery {
    pub peer: SocketAddr,
    pub port: u16,
    pub sequence: Option<u32>,
    pub levels: bool,
}

type Secure = StreamOwned<ServerConnection, Timed>;

fn finish(tls: &mut Secure) -> io::Result<()> {
    tls.conn.send_close_notify();
    tls.flush()
}

// Recompute each socket timeout from the same absolute deadline. Receiving
// another byte or TLS fragment must not buy another whole read interval.
struct Timed {
    socket: TcpStream,
    deadline: Instant,
}
impl Timed {
    fn left(&self) -> io::Result<Duration> {
        self.deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or(io::ErrorKind::TimedOut.into())
    }
}

impl Read for Timed {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.socket.set_read_timeout(Some(self.left()?))?;
        self.socket.read(buf)
    }
}
impl Write for Timed {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.socket.set_write_timeout(Some(self.left()?))?;
        self.socket.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}

mod pairing;
pub use pairing::{Credentials, Offer, Outcome};

#[cfg(test)]
mod tests;

mod registration;
pub use registration::{Enrollment, InputRoute, Registration};

pub mod input;
