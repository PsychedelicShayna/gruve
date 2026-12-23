//! Wire handling for the Rust Voice Portal receiver. Go still owns the listeners.
#![forbid(unsafe_code)]

use std::io::Read;
use subtle::ConstantTimeEq;

pub mod clipboard;
pub mod control;

const MAX_TEXT: usize = 1 << 20;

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

    fn matches(&self, field: &[u8]) -> bool {
        bool::from(field.ct_eq(&self.0))
    }
}

// VPCT and VPCL both require NUL-free UTF-8. Each caller first checks its
// own operation limit to distinguish oversized frames from malformed text.
fn read_text(reader: &mut impl Read, len: usize) -> Option<String> {
    if len > MAX_TEXT {
        return None;
    }
    let mut data = vec![0; len];
    reader.read_exact(&mut data).ok()?;
    let text = String::from_utf8(data).ok()?;
    (!text.contains('\0')).then_some(text)
}

#[cfg(target_os = "linux")]
pub mod phones;

#[cfg(target_os = "linux")]
pub mod tls;

#[cfg(target_os = "linux")]
pub mod audio;

#[cfg(target_os = "linux")]
pub use tls::input;
