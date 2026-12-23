//! Credential checks for the Go v1 phone registry. The host chooses when
//! to reload, or keeps a [Watcher] alive while serving managed sessions.
//! No token, verifier or registry contents appear in diagnostic output.
mod file;
mod watch;
pub use watch::Watcher;
mod writer;
pub use writer::{IssueError, Issued, PhoneInfo, Roster, init, issue, list, remove, rename};

/// Check the proposed label before opening an invitation. Empty requests
/// an automatic name derived from the public ID.
pub fn valid_registration_name(name: &str) -> bool {
    name.is_empty() || file::valid_name(name)
}

use crate::Token;
use file::{Snapshot, Verifiers};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::{Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Condvar, Mutex, Weak,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;
use std::{fmt, io};
use subtle::ConstantTimeEq;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistryError {
    Unavailable,
    Unsafe,
    Invalid,
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unavailable => "phone registry unavailable",
            Self::Unsafe => "unsafe phone registry path or permissions",
            Self::Invalid => "invalid phone registry contents",
        })
    }
}
impl std::error::Error for RegistryError {}
impl From<io::Error> for RegistryError {
    fn from(_: io::Error) -> Self {
        Self::Unavailable
    }
}
impl From<rustix::io::Errno> for RegistryError {
    fn from(_: rustix::io::Errno) -> Self {
        Self::Unavailable
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Audio,
    Input,
}

struct Generation {
    id: Option<String>,
    valid: AtomicBool,
    wait: Mutex<Vec<Weak<TcpStream>>>,
    revoked: Condvar,
}

/// One authorization lifetime. The same phone has the same generation on
/// both listeners. This is an ownership marker, not a grant for another scope.
#[derive(Clone)]
pub struct Permit(Arc<Generation>);

impl Permit {
    fn new(id: Option<String>) -> Self {
        Self(Arc::new(Generation {
            id,
            valid: AtomicBool::new(true),
            wait: Mutex::default(),
            revoked: Condvar::new(),
        }))
    }
    /// Cheap enough to recheck immediately before delivery of each audio frame.
    pub fn is_valid(&self) -> bool {
        self.0.valid.load(Ordering::Acquire)
    }

    /// Wait up to `timeout` for invalidation. Returns true once revoked.
    pub fn wait_revoked(&self, timeout: Duration) -> bool {
        let guard = self.0.wait.lock().unwrap();
        let _result = self
            .0
            .revoked
            .wait_timeout_while(guard, timeout, |_| self.is_valid())
            .unwrap();
        !self.is_valid()
    }

    pub fn same_generation(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Public pairing ID, or None for the shared credential.
    pub fn phone_id(&self) -> Option<&str> {
        self.0.id.as_deref()
    }

    // Keep only weak handles. Aborted sessions cannot keep an fd alive
    // or accidentally close a new connection reusing its descriptor.
    pub(crate) fn interrupt_on_revoke(&self, socket: &Arc<TcpStream>) -> bool {
        let mut handles = self.0.wait.lock().unwrap();
        if !self.is_valid() {
            return false;
        }
        handles.retain(|h| h.strong_count() != 0);
        handles.push(Arc::downgrade(socket));
        true
    }

    fn revoke(&self) {
        let mut handles = self.0.wait.lock().unwrap();
        self.0.valid.store(false, Ordering::Release);
        for socket in handles.drain(..).filter_map(|h| h.upgrade()) {
            let _ = socket.shutdown(Shutdown::Both);
        }
        self.0.revoked.notify_all();
    }
}

struct Entry {
    verifiers: Verifiers,
    permit: Permit,
}

#[derive(Default)]
struct Active {
    shared: Option<Permit>,
    phones: HashMap<String, Entry>,
}

impl Active {
    fn apply(&mut self, snapshot: Snapshot) {
        if snapshot.shared {
            self.shared.get_or_insert_with(|| Permit::new(None));
        } else if let Some(p) = self.shared.take() {
            p.revoke();
        }
        self.phones.retain(|id, entry| {
            let keep = snapshot.phones.get(id) == Some(&entry.verifiers);
            if !keep {
                entry.permit.revoke();
            }
            keep
        });
        for (id, verifiers) in snapshot.phones {
            self.phones.entry(id).or_insert_with_key(|id| Entry {
                verifiers,
                permit: Permit::new(Some(id.clone())),
            });
        }
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        if let Some(p) = &self.shared {
            p.revoke();
        }
        for entry in self.phones.values() {
            entry.permit.revoke();
        }
    }
}

struct Inner {
    path: Option<PathBuf>,
    active: Mutex<Active>,
}

/// Clone to share a single registry across the host's listeners. Dropping
/// the last owner invalidates any remaining permits.
#[derive(Clone)]
pub struct Registry(Arc<Inner>);

impl Registry {
    pub(crate) fn managed_path(&self) -> Option<&Path> {
        self.0.path.as_deref()
    }
    /// Explicit opt-out only. Never use this to recover from a failed open.
    pub fn legacy() -> Self {
        Self(Arc::new(Inner {
            path: None,
            active: Mutex::new(Active {
                shared: Some(Permit::new(None)),
                phones: HashMap::new(),
            }),
        }))
    }

    pub fn open(path: impl AsRef<Path>) -> Result<Self, RegistryError> {
        let registry = Self(Arc::new(Inner {
            path: Some(path.as_ref().to_owned()),
            active: Mutex::default(),
        }));
        registry.reload()?;
        Ok(registry)
    }

    // Serialize disk reads with publication. A slow older read must never
    // replace a newer revocation. No disk reads occur on the audio path.
    fn refresh(&self) -> Result<std::sync::MutexGuard<'_, Active>, RegistryError> {
        let mut active = self.0.active.lock().unwrap();
        if let Some(path) = &self.0.path {
            match file::read(path) {
                Ok(snapshot) => active.apply(snapshot),
                Err(err) => {
                    *active = Active::default();
                    return Err(err);
                }
            }
        }
        Ok(active)
    }

    /// Failed reads revoke all managed and shared access. Restoring the
    /// file creates new generations and never re-enables a revoked permit.
    pub fn reload(&self) -> Result<(), RegistryError> {
        self.refresh().map(drop)
    }

    /// Authenticate the exact 32-byte request field, including any padding.
    /// Supply this listener's own configured shared token. Audio credentials
    /// also cover health and clipboard. Input needs independent authorization.
    pub fn authorize(&self, scope: Scope, presented: &[u8; 32], shared: &Token) -> Option<Permit> {
        let active = self.refresh().ok()?;
        if shared.matches(presented) {
            return active.shared.clone();
        }
        let domain = match scope {
            Scope::Audio => b"voiceportal-phone-audio-v1:",
            Scope::Input => b"voiceportal-phone-input-v1:",
        };
        let hash: [u8; 32] = Sha256::new()
            .chain_update(domain)
            .chain_update(presented)
            .finalize()
            .into();
        active.phones.values().find_map(|entry| {
            let expected = match scope {
                Scope::Audio => &entry.verifiers.audio,
                Scope::Input => entry.verifiers.input.as_ref()?,
            };
            bool::from(expected.ct_eq(&hash)).then(|| entry.permit.clone())
        })
    }
}

#[cfg(test)]
mod tests;
