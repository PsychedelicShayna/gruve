//! VPCL v1 clipboard requests. One request per pinned TLS connection.
//! The response is a single status byte.

use crate::{MAX_TEXT, Token, read_text};
use std::io::{self, Read, Write};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum PasteMethod {
    Default = 0,
    CtrlV = 1,
    CtrlShiftV = 2,
    CtrlInsert = 3,
    PlainP = 4,
    Type = 5,
    ClipboardOnly = 6,
}

/// The handler resolves Default against the host's configured paste method.
/// Never log this request. Its contents may be private.
pub struct Request {
    pub method: PasteMethod,
    pub text: String,
}

/// Only the statuses produced before touching the desktop.
#[derive(Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Rejection {
    Malformed = 1,
    Auth = 2,
    Disabled = 3,
    TooLarge = 4,
}

/// Mirror Go's clipServer.process through the point where it calls apply.
/// Check the size before authentication, and authentication before reporting
/// whether the clipboard is enabled. All three checks precede the body read.
/// Set a deadline on the transport before calling this function.
pub fn read_request(
    reader: &mut impl Read,
    token: &Token,
    enabled: bool,
) -> Result<Request, Rejection> {
    read_authorized(reader, |field| token.matches(field).then_some(()), enabled)
        .map(|(request, ())| request)
}

pub(crate) fn read_authorized<P>(
    reader: &mut impl Read,
    check: impl FnOnce(&[u8; 32]) -> Option<P>,
    enabled: bool,
) -> Result<(Request, P), Rejection> {
    use Rejection::*;
    let mut header = [0; 44];
    reader.read_exact(&mut header).map_err(|_| Malformed)?;
    if &header[..6] != b"VPCL\x01\x01" || header[7] != 0 {
        return Err(Malformed);
    }
    let method = match header[6] {
        0 => PasteMethod::Default,
        1 => PasteMethod::CtrlV,
        2 => PasteMethod::CtrlShiftV,
        3 => PasteMethod::CtrlInsert,
        4 => PasteMethod::PlainP,
        5 => PasteMethod::Type,
        6 => PasteMethod::ClipboardOnly,
        _ => return Err(Malformed),
    };
    let len = u32::from_be_bytes([header[8], header[9], header[10], header[11]]) as usize;
    if len > MAX_TEXT {
        return Err(TooLarge);
    }
    let permit = check(header[12..].try_into().expect("fixed header")).ok_or(Auth)?;
    if !enabled {
        return Err(Disabled);
    }
    let text = read_text(reader, len).ok_or(Malformed)?;
    Ok((Request { method, text }, permit))
}

/// Code 6 means the clipboard already changed, unlike VPCR's unsupported
/// operation. A phone must not blindly retry an uncertain paste.
#[derive(Debug, PartialEq, Eq)]
pub enum Reply {
    Success,
    Rejected(Rejection),
    SetFailed,
    PasteFailed,
    Busy,
}

/// Send the single VPCL status byte. Flush buffered output before closing.
pub fn write_reply(writer: &mut impl Write, reply: Reply) -> io::Result<()> {
    let code = match reply {
        Reply::Success => 0,
        Reply::Rejected(reason) => reason as u8,
        Reply::SetFailed => 5,
        Reply::PasteFailed => 6,
        Reply::Busy => 7,
    };
    writer.write_all(&[code])
}

#[cfg(target_os = "linux")]
mod service;
#[cfg(target_os = "linux")]
pub use service::{Backend, Failed, Service};
