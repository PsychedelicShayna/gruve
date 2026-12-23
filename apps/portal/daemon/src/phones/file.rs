//! Read the Go writer's canonical v1 registry without following final symlinks.
use super::RegistryError::{self, Invalid, Unsafe};
use regex::Regex;
use rustix::fs::{Mode, OFlags, open, openat};
use serde::de::{MapAccess, Visitor, value::MapAccessDeserializer};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::File;
use std::io::Read;
use std::marker::PhantomData;
use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
use std::path::Path;
use std::sync::LazyLock;

const LIMIT: u64 = 256 << 10;
pub(super) const MAX_PHONES: usize = 128;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Book {
    pub version: u32,
    pub shared_enabled: bool,
    #[serde(deserialize_with = "phone_list")]
    pub phones: Vec<Phone>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Phone {
    pub id: String,
    pub name: String,
    pub audio_verifier: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_verifier: Option<String>,
}

// Derived struct decoders also accept positional arrays. Restrict the
// registry and every record to the named JSON objects understood by Go.
struct Object<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Named<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for Named<T> {
            type Value = Object<T>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a registry object")
            }
            fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<Self::Value, M::Error> {
                T::deserialize(MapAccessDeserializer::new(map)).map(Object)
            }
        }
        deserializer.deserialize_map(Named(PhantomData))
    }
}

fn phone_list<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Phone>, D::Error> {
    let phones = Vec::<Object<Phone>>::deserialize(deserializer)?;
    Ok(phones.into_iter().map(|phone| phone.0).collect())
}

#[derive(PartialEq, Eq)]
pub(super) struct Verifiers {
    pub audio: [u8; 32],
    pub input: Option<[u8; 32]>,
}

pub(super) struct Snapshot {
    pub shared: bool,
    pub phones: HashMap<String, Verifiers>,
}

// Go 1.26 unicode.IsPrint accepts categories L, M, N, P, S and ASCII space.
// Limit the tables to Unicode 15.0 so the two receivers accept the same names.
pub(super) fn valid_name(s: &str) -> bool {
    static PRINT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\A[ \pL\pM\pN\pP\pS&&\p{Age=15.0}]+\z").expect("static Unicode classes")
    });
    s.trim() == s && s.chars().count() <= 64 && PRINT.is_match(s)
}

fn lower_hex(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn verifier(s: &str, seen: &mut HashSet<[u8; 32]>) -> Result<[u8; 32], RegistryError> {
    if !lower_hex(s, 64) {
        return Err(Invalid);
    }
    let mut bytes = [0; 32];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).map_err(|_| Invalid)?;
    }
    seen.insert(bytes).then_some(bytes).ok_or(Invalid)
}

pub(super) fn validate(book: &Book) -> Result<Snapshot, RegistryError> {
    if book.version != 1 || book.phones.len() > MAX_PHONES {
        return Err(Invalid);
    }
    let mut phones = HashMap::new();
    let mut seen = HashSet::new();
    for p in &book.phones {
        if !lower_hex(&p.id, 16) || !valid_name(&p.name) {
            return Err(Invalid);
        }
        let audio = verifier(&p.audio_verifier, &mut seen)?;
        let input = p
            .input_verifier
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|s| verifier(s, &mut seen))
            .transpose()?;
        if phones
            .insert(p.id.clone(), Verifiers { audio, input })
            .is_some()
        {
            return Err(Invalid);
        }
    }
    Ok(Snapshot {
        shared: book.shared_enabled,
        phones,
    })
}

pub(super) fn parent(path: &Path) -> Result<&Path, RegistryError> {
    // Path::components normalizes separators and dot segments. The Go
    // configuration requires a clean, absolute Unix path as supplied.
    if !path.is_absolute()
        || path.as_os_str().as_bytes()[1..]
            .split(|b| *b == b'/')
            .any(|s| matches!(s, b"" | b"." | b".."))
    {
        return Err(Unsafe);
    }
    path.parent().ok_or(Unsafe)
}

pub(super) fn checked_dir(path: &Path) -> Result<(File, &OsStr), RegistryError> {
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let dir = File::from(open(
        parent(path)?,
        flags | OFlags::DIRECTORY,
        Mode::empty(),
    )?);
    let owner = rustix::process::geteuid().as_raw();
    let st = dir.metadata()?;
    if st.uid() != owner || st.mode() & 0o022 != 0 {
        return Err(Unsafe);
    }
    Ok((dir, path.file_name().ok_or(Unsafe)?))
}

// Use the directory we checked even if the name is replaced concurrently.
// Return the validated records for editor use alongside the lookup table.
pub(super) fn read_book_at(dir: &File, name: &OsStr) -> Result<(Book, Snapshot), RegistryError> {
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let owner = rustix::process::geteuid().as_raw();
    let file = File::from(openat(dir, name, flags, Mode::empty())?);
    let st = file.metadata()?;
    if !st.is_file() || st.uid() != owner || st.mode() & 0o777 != 0o600 {
        return Err(Unsafe);
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(Invalid);
    }
    let Object(book) = serde_json::from_slice(&bytes).map_err(|_| Invalid)?;
    let snapshot = validate(&book)?;
    Ok((book, snapshot))
}

pub(super) fn read(path: &Path) -> Result<Snapshot, RegistryError> {
    let (dir, name) = checked_dir(path)?;
    read_book_at(&dir, name).map(|(_, snapshot)| snapshot)
}
