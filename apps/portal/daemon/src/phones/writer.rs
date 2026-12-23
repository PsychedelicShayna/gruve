//! Atomic updates shared with the Go pairing command. Coordinate writers on
//! the directory, since replacing the registry changes its inode.
use super::{
    RegistryError,
    file::{self, Book, Phone},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rustix::{
    fs::{
        AtFlags, FlockOperation, Mode, OFlags, fchmod, flock, linkat, openat, renameat, unlinkat,
    },
    io::Errno,
    rand::{GetRandomFlags, getrandom},
};
use sha2::{Digest, Sha256};
use std::{
    fmt,
    fs::{DirBuilder, File},
    io::Write,
    os::unix::fs::DirBuilderExt,
    path::Path,
    thread,
    time::{Duration, Instant},
};

/// Delivered to one authenticated pairing connection. Never log these fields.
pub struct Issued {
    pub id: String,
    pub audio: String,
    pub input: Option<String>,
}

#[derive(serde::Serialize)]
pub struct PhoneInfo {
    pub id: String,
    pub name: String,
    pub input: bool,
}

#[derive(serde::Serialize)]
pub struct Roster {
    pub shared_enabled: bool,
    pub phones: Vec<PhoneInfo>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum IssueError {
    Registry(RegistryError),
    Busy,
    Exists,
    InvalidName,
    NotFound,
    Full,
    Collision,
    /// Publication succeeded but cleanup or directory sync failed.
    /// An issuance includes its public ID for reconciling the roster.
    Unconfirmed {
        issued_id: Option<String>,
    },
}

impl fmt::Display for IssueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Registry(e) => return e.fmt(f),
            Self::Busy => "phone registry busy",
            Self::Exists => "phone registry already exists",
            Self::InvalidName => "invalid phone name",
            Self::NotFound => "unknown phone ID",
            Self::Full => "phone registry full",
            Self::Collision => "credential collision",
            Self::Unconfirmed { .. } => "registry update unconfirmed, check the phone list",
        })
    }
}
impl std::error::Error for IssueError {}
impl From<RegistryError> for IssueError {
    fn from(e: RegistryError) -> Self {
        Self::Registry(e)
    }
}
impl From<Errno> for IssueError {
    fn from(e: Errno) -> Self {
        Self::Registry(e.into())
    }
}
impl From<std::io::Error> for IssueError {
    fn from(e: std::io::Error) -> Self {
        Self::Registry(e.into())
    }
}

fn random<const N: usize>() -> Result<[u8; N], IssueError> {
    let mut bytes = [0; N];
    let mut rest = bytes.as_mut_slice();
    while !rest.is_empty() {
        match getrandom(&mut *rest, GetRandomFlags::empty()) {
            Ok(0) => return Err(RegistryError::Unavailable.into()),
            Ok(n) => rest = &mut rest[n..],
            Err(Errno::INTR) => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(bytes)
}

fn hash(domain: &str, token: &str) -> String {
    let digest = Sha256::new()
        .chain_update(format!("voiceportal-phone-{domain}-v1:"))
        .chain_update(token)
        .finalize();
    format!("{digest:x}")
}

fn lock(dir: &File) -> Result<(), IssueError> {
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        match flock(dir, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => return Ok(()),
            Err(Errno::WOULDBLOCK | Errno::INTR) => {
                if Instant::now() >= deadline {
                    return Err(IssueError::Busy);
                }
                thread::sleep(Duration::from_millis(5));
            }
            Err(e) => return Err(e.into()),
        }
    }
}

// All operations below use the descriptor opened and checked by the reader.
// The directory lock lives until the last sync has finished.
fn change<T>(
    path: &Path,
    create: bool,
    edit: impl FnOnce(&mut Book) -> Result<T, IssueError>,
) -> Result<T, IssueError> {
    let (dir, name) = file::checked_dir(path)?;
    lock(&dir)?;
    let mut book = if create {
        Book {
            version: 1,
            shared_enabled: true,
            phones: Vec::new(),
        }
    } else {
        file::read_book_at(&dir, name)?.0
    };
    let value = edit(&mut book)?;
    file::validate(&book)?;
    let temp = format!(".phones-{:032x}", u128::from_le_bytes(random()?));
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC | OFlags::NOFOLLOW;
    let mode = Mode::RUSR | Mode::WUSR;
    let mut f = File::from(openat(&dir, temp.as_str(), flags, mode)?);
    let publish = (|| -> Result<(), IssueError> {
        fchmod(&f, mode)?;
        let mut bytes = serde_json::to_vec(&book).map_err(|_| RegistryError::Unavailable)?;
        bytes.push(b'\n');
        f.write_all(&bytes)?;
        f.sync_all()?;
        if create {
            match linkat(&dir, temp.as_str(), &dir, name, AtFlags::empty()) {
                Err(Errno::EXIST) => return Err(IssueError::Exists),
                other => other?,
            }
        } else {
            renameat(&dir, temp.as_str(), &dir, name)?;
        }
        Ok(())
    })();
    let cleanup_failed =
        (create || publish.is_err()) && unlinkat(&dir, temp.as_str(), AtFlags::empty()).is_err();
    publish?;
    if dir.sync_all().is_err() || cleanup_failed {
        return Err(IssueError::Unconfirmed { issued_id: None });
    }
    Ok(value)
}

/// Initialize once without replacing any existing file. The host supplies an
/// absolute path under its own trusted configuration directory.
pub fn init(path: &Path) -> Result<(), IssueError> {
    DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(file::parent(path)?)?;
    change(path, true, |_| Ok(()))
}

/// Issue independent audio and input credentials. Only pass a shared input
/// token when the authenticated route is eligible for remote control.
pub fn issue(
    path: &Path,
    name: &str,
    shared_audio: &str,
    shared_input: Option<&str>,
) -> Result<Issued, IssueError> {
    if !name.is_empty() && !file::valid_name(name) {
        return Err(IssueError::InvalidName);
    }
    let audio = format!("vp1_{}", URL_SAFE_NO_PAD.encode(random::<21>()?));
    let input = if let Some(shared) = shared_input {
        let key = format!("{:032x}", u128::from_be_bytes(random()?));
        if key.eq_ignore_ascii_case(shared) || key.eq_ignore_ascii_case(shared_audio) {
            return Err(IssueError::Collision);
        }
        Some(key)
    } else {
        None
    };
    if audio == shared_audio {
        return Err(IssueError::Collision);
    }
    let id = hash("id", &audio)[..16].to_owned();
    let issued_id = id.clone();
    change(path, false, |book| {
        if book.phones.len() >= file::MAX_PHONES {
            return Err(IssueError::Full);
        }
        if book.phones.iter().any(|phone| phone.id == id) {
            return Err(IssueError::Collision);
        }
        book.phones.push(Phone {
            name: if name.is_empty() {
                format!("Phone {}", &id[..6])
            } else {
                name.to_owned()
            },
            id: id.clone(),
            audio_verifier: hash("audio", &audio),
            input_verifier: input.as_ref().map(|key| hash("input", key)),
        });
        Ok(Issued { id, audio, input })
    })
    .map_err(|error| match error {
        IssueError::Unconfirmed { .. } => IssueError::Unconfirmed {
            issued_id: Some(issued_id),
        },
        other => other,
    })
}

/// Only public IDs, names and capability flags leave the registry.
pub fn list(path: &Path) -> Result<Roster, RegistryError> {
    let (dir, name) = file::checked_dir(path)?;
    let (book, _) = file::read_book_at(&dir, name)?;
    Ok(Roster {
        shared_enabled: book.shared_enabled,
        phones: book
            .phones
            .into_iter()
            .map(|p| PhoneInfo {
                id: p.id,
                name: p.name,
                input: p.input_verifier.is_some_and(|v| !v.is_empty()),
            })
            .collect(),
    })
}

pub fn rename(path: &Path, id: &str, name: &str) -> Result<(), IssueError> {
    if !file::valid_name(name) {
        return Err(IssueError::InvalidName);
    }
    change(path, false, |book| {
        let phone = book
            .phones
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or(IssueError::NotFound)?;
        phone.name = name.to_owned();
        Ok(())
    })
}

pub fn remove(path: &Path, id: &str) -> Result<(), IssueError> {
    change(path, false, |book| {
        let i = book
            .phones
            .iter()
            .position(|p| p.id == id)
            .ok_or(IssueError::NotFound)?;
        book.phones.remove(i);
        Ok(())
    })
}
