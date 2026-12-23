//! VPCT v1 requests inside a pinned TLS connection. Mirrors Go's readPortal.

use std::io::Read;
use subtle::ConstantTimeEq;

const MAX_TEXT: usize = 1 << 20;
const MAX_ACTION: usize = 64;

/// The caller supplies the token for this listener. Input uses a separate token.
pub struct Token([u8; 32]);

impl Token {
    /// Accept the configured token bytes and pad exactly as the Android frame does.
    pub fn new(value: &[u8]) -> Option<Self> {
        if value.is_empty() || value.len() > 32 {
            return None;
        }
        let mut bytes = [0; 32];
        bytes[..value.len()].copy_from_slice(value);
        Some(Self(bytes))
    }
}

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
    Malformed = 1,
    Auth = 2,
    TooLarge = 4,
    Unsupported = 6,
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
    if !bool::from(header[12..].ct_eq(&token.0)) {
        return Err(reject(Status::Auth));
    }
    let len = u32::from_be_bytes([header[8], header[9], header[10], header[11]]) as usize;
    read_body(reader, op, len).map_err(reject)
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

fn read_body(reader: &mut impl Read, op: u8, len: usize) -> Result<Request, Status> {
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
            let mut data = vec![0; len];
            reader.read_exact(&mut data).map_err(|_| Malformed)?;
            let text = String::from_utf8(data).map_err(|_| Malformed)?;
            if op == 22 {
                if text.contains('\0') {
                    return Err(Malformed);
                }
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
