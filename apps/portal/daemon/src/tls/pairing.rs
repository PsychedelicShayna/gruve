//! Temporary pinned pairing. One shared offer across all advertised routes.
use super::{Endpoint, Secure, finish};
use serde_json::json;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::num::NonZeroU16;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};
use subtle::ConstantTimeEq;

const LIFETIME: Duration = Duration::from_secs(90);
const MAX_FAILURES: u8 = 5;

/// Host-issued secrets. Never log these or place them in the invitation.
pub struct Credentials {
    pub port: NonZeroU16,
    pub token: String,
    pub input: Option<(NonZeroU16, String)>,
}

impl Credentials {
    fn body(&self) -> Option<String> {
        if self.token.is_empty()
            || self.token.len() > 32
            || self.token.trim() != self.token
            || self.token.contains('\0')
        {
            return None;
        }
        let mut reply = json!({"status":"ok","port":self.port,"token":self.token});
        if let Some((port, input)) = &self.input {
            if input.len() != 32
                || !input.bytes().all(|b| b.is_ascii_hexdigit())
                || input.eq_ignore_ascii_case(&self.token)
            {
                return None;
            }
            reply["input_port"] = json!(port);
            reply["input_token"] = json!(input);
        }
        Some(reply.to_string())
    }
}

#[derive(PartialEq, Eq, Debug)]
pub enum Outcome {
    /// Invalid request, expired, locked or already used.
    Rejected,
    /// The host declined issuance or returned unusable credentials.
    IssueFailed,
    /// The code is spent but the receipt is missing or delivery failed.
    Unconfirmed,
    Confirmed,
}

#[derive(Default)]
struct Claims {
    used: bool,
    failures: u8,
}

/// Never clone the code into a second offer. Share this object via Arc.
pub struct Offer {
    endpoint: Endpoint,
    code: String,
    expires: Instant,
    wall_expires: SystemTime,
    claims: Mutex<Claims>,
}

impl Endpoint {
    pub fn offer(&self) -> io::Result<Offer> {
        let mut bytes = [0; 32];
        self.0
            .crypto_provider()
            .secure_random
            .fill(&mut bytes)
            .map_err(|_| io::Error::other("cannot generate offer"))?;
        Ok(Offer {
            endpoint: self.clone(),
            code: bytes.iter().map(|b| format!("{b:02x}")).collect(),
            expires: Instant::now() + LIFETIME,
            wall_expires: SystemTime::now() + LIFETIME,
            claims: Mutex::default(),
        })
    }
}

impl Offer {
    /// Secret QR field. Do not put this in arguments or logs.
    pub fn code(&self) -> &str {
        &self.code
    }

    fn expired(&self) -> bool {
        Instant::now() >= self.expires || SystemTime::now() >= self.wall_expires
    }

    /// Stop admitting connections once false. Allow already claimed work
    /// to complete the bounded response and receipt exchange.
    pub fn accepting(&self) -> bool {
        let claims = self.claims.lock().unwrap();
        !claims.used && claims.failures < MAX_FAILURES && !self.expired()
    }

    fn claim(&self, request: &[u8; 68]) -> Result<(), &'static str> {
        let mut claims = self.claims.lock().unwrap();
        if claims.used {
            return Err("used");
        }
        if self.expired() {
            return Err("expired");
        }
        if claims.failures >= MAX_FAILURES {
            return Err("invalid");
        }
        if &request[..4] != b"VPP1" || !bool::from(self.code.as_bytes().ct_eq(&request[4..])) {
            claims.failures += 1;
            return Err("invalid");
        }
        claims.used = true;
        Ok(())
    }

    /// Serve a socket accepted on a dedicated pairing listener. The host
    /// must bound the callback and grant input only on a matching local
    /// endpoint and an allowed remote address. Commit issuance before
    /// returning credentials. On uncertain delivery do not issue again.
    pub fn serve(
        &self,
        socket: TcpStream,
        issue: impl FnOnce(SocketAddr, SocketAddr) -> Option<Credentials>,
    ) -> io::Result<Outcome> {
        let local = socket.local_addr()?;
        let peer = socket.peer_addr()?;
        let mut stream = self.endpoint.accept(socket)?;
        let mut request = [0; 68];
        // Keep the original four-second handshake deadline for VPP1.
        stream.read_exact(&mut request)?;
        stream.sock.left()?;
        if let Err(status) = self.claim(&request) {
            send(&mut stream, &json!({"status":status}).to_string())?;
            finish(&mut stream)?;
            return Ok(Outcome::Rejected);
        }
        let Some(body) = issue(local, peer).and_then(|credentials| credentials.body()) else {
            let _ = send(&mut stream, r#"{"status":"invalid"}"#);
            let _ = finish(&mut stream);
            return Ok(Outcome::IssueFailed);
        };
        if send(&mut stream, &body).is_err() {
            return Ok(Outcome::Unconfirmed);
        }
        stream.sock.deadline = Instant::now() + Duration::from_secs(5);
        let mut receipt = [0; 4];
        let confirmed = stream.read_exact(&mut receipt).is_ok() && receipt == *b"VPA1";
        let _ = finish(&mut stream);
        Ok(if confirmed {
            Outcome::Confirmed
        } else {
            Outcome::Unconfirmed
        })
    }
}

fn send(stream: &mut Secure, body: &str) -> io::Result<()> {
    if body.len() > 4096 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut frame = Vec::with_capacity(body.len() + 8);
    frame.extend_from_slice(b"VPR1");
    frame.extend_from_slice(&(body.len() as u32).to_be_bytes());
    frame.extend_from_slice(body.as_bytes());
    stream.sock.deadline = Instant::now() + Duration::from_secs(2);
    stream.write_all(&frame)?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_clocks_and_failure_budget_stop_redemption() {
        let endpoint = super::super::tests::identity().0;
        for clock in 0..3 {
            let mut offer = endpoint.offer().unwrap();
            let mut request = [0; 68];
            request[..4].copy_from_slice(b"VPP1");
            request[4..].copy_from_slice(offer.code().as_bytes());
            match clock {
                0 => offer.expires = Instant::now(),
                1 => offer.wall_expires = SystemTime::now(),
                _ => {
                    for _ in 0..5 {
                        assert!(offer.accepting());
                        assert_eq!(offer.claim(&[0; 68]), Err("invalid"));
                    }
                }
            }
            assert!(!offer.accepting());
            assert_eq!(
                offer.claim(&request),
                Err(if clock == 2 { "invalid" } else { "expired" })
            );
        }
    }
}
