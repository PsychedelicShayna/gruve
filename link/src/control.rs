//! VPCT requests and VPCR replies inside a pinned TLS connection.

pub use crate::Token;
use crate::{MAX_TEXT, read_text};
use std::io::{self, Read, Write};

const MAX_ACTION: usize = 64;

/// Only frame-level checks happen here. The handler still needs to authorize
/// the operation, validate input ranges and track held keys and buttons.
/// Avoid Debug on requests and tokens so errors cannot log private text.
#[derive(PartialEq, Eq)]
pub enum Request {
    Health {
        port: u16,
        sequence: Option<u32>,
        levels: bool,
    },
    Audio,
    Open,
    Move {
        x: i16,
        y: i16,
    },
    Button {
        button: u8,
        action: u8,
    },
    Key {
        key: u16,
        modifiers: u8,
        action: u8,
    },
    Heartbeat,
    Close,
    Text(String),
    Action(String),
}

#[derive(Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Status {
    Success = 0,
    Malformed = 1,
    Auth = 2,
    Disabled = 3,
    TooLarge = 4,
    OperationFailed = 5,
    Unsupported = 6,
    Busy = 7,
    NotOpen = 8,
}

/// VPCR echoes the raw opcode even when unknown, or zero for a short header.
#[derive(Debug, PartialEq, Eq)]
pub struct Rejection {
    pub op: u8,
    pub status: Status,
}

/// Read exactly one VPCT frame. Close the connection on any rejection, as the
/// body may still be unread. Set a read deadline on the transport before use.
pub fn read_request(reader: &mut impl Read, token: &Token) -> Result<Request, Rejection> {
    read_authorized(reader, |field| token.matches(field).then_some(()))
        .map(|(_, request, ())| request)
}

pub(crate) fn read_authorized<P>(
    reader: &mut impl Read,
    check: impl FnOnce(&[u8; 32]) -> Option<P>,
) -> Result<(u8, Request, P), Rejection> {
    let mut header = [0; 44];
    reader.read_exact(&mut header).map_err(|_| Rejection {
        op: 0,
        status: Status::Malformed,
    })?;
    let op = header[5];
    let reject = |status| Rejection { op, status };
    if &header[..4] != b"VPCT" || header[6..8] != [0, 0] {
        return Err(reject(Status::Malformed));
    }
    if header[4] != 1 {
        return Err(reject(Status::Unsupported));
    }
    let field: &[u8; 32] = header[12..].try_into().expect("fixed header");
    let permit = check(field).ok_or_else(|| reject(Status::Auth))?;
    let len = u32::from_be_bytes([header[8], header[9], header[10], header[11]]) as usize;
    read_body(reader, op, len)
        .map(|request| (op, request, permit))
        .map_err(reject)
}

// Go distinguishes oversized fixed requests (>8 bytes) from a wrong
// per-operation length. In both cases reject before touching the payload.
fn fixed<const N: usize>(reader: &mut impl Read, len: usize) -> Result<[u8; N], Status> {
    if len > 8 {
        return Err(Status::TooLarge);
    }
    if len != N {
        return Err(Status::Malformed);
    }
    let mut data = [0; N];
    reader
        .read_exact(&mut data)
        .map_err(|_| Status::Malformed)?;
    Ok(data)
}

pub(crate) fn read_body(reader: &mut impl Read, op: u8, len: usize) -> Result<Request, Status> {
    use Status::{Malformed, TooLarge, Unsupported};

    Ok(match op {
        1 => {
            let [a, b, flags, reserved, e, f, g, h] = fixed(reader, len)?;
            let port = u16::from_be_bytes([a, b]);
            let sequence = (flags & 1 != 0).then_some(u32::from_be_bytes([e, f, g, h]));
            if flags & !3 != 0 || reserved != 0 || (sequence.is_some() && port == 0) {
                return Err(Malformed);
            }
            Request::Health {
                port,
                sequence,
                levels: flags & 2 != 0,
            }
        }
        2 | 16 | 20 | 21 => {
            fixed::<0>(reader, len)?;
            match op {
                2 => Request::Audio,
                16 => Request::Open,
                20 => Request::Heartbeat,
                _ => Request::Close,
            }
        }
        17 => {
            let [a, b, c, d] = fixed(reader, len)?;
            Request::Move {
                x: i16::from_be_bytes([a, b]),
                y: i16::from_be_bytes([c, d]),
            }
        }
        18 => {
            let [button, action] = fixed(reader, len)?;
            Request::Button { button, action }
        }
        19 => {
            let [a, b, modifiers, action] = fixed(reader, len)?;
            Request::Key {
                key: u16::from_be_bytes([a, b]),
                modifiers,
                action,
            }
        }
        22 | 23 => {
            let limit = if op == 22 { MAX_TEXT } else { MAX_ACTION };
            if len > limit {
                return Err(TooLarge);
            }
            let text = read_text(reader, len).ok_or(Malformed)?;
            if op == 22 {
                Request::Text(text)
            } else {
                if text.is_empty()
                    || !text
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
                {
                    return Err(Malformed);
                }
                Request::Action(text)
            }
        }
        _ => return Err(Unsupported),
    })
}

/// Write one VPCR v1 frame. The handler supplies a serialized JSON object or
/// `None` for an empty object. This framing layer does not parse JSON. Like Go,
/// replace an oversized body before sending any part of the original frame.
///
/// Echo the request opcode, including `Rejection::op` for unknown operations.
/// Set a whole-frame deadline, flush buffered output and close on write failure.
pub fn write_reply(
    writer: &mut impl Write,
    op: u8,
    status: Status,
    json: Option<&str>,
) -> io::Result<()> {
    let (status, body) = match json.unwrap_or("{}") {
        body if body.len() > 16384 => (Status::TooLarge, r#"{"message":"response too large"}"#),
        body if body.len() < 2 => return Err(io::ErrorKind::InvalidInput.into()),
        body => (status, body),
    };
    let mut header = [0; 12];
    header[..4].copy_from_slice(b"VPCR");
    header[4..7].copy_from_slice(&[1, op, status as u8]);
    header[8..].copy_from_slice(&(body.len() as u32).to_be_bytes());
    writer.write_all(&header)?;
    writer.write_all(body.as_bytes())
}
