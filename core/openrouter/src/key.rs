//! The key for the service, read from where GRUVE's sign-in keeps it.
//!
//! The file is written by `core/signin`. It is Base64 twice over, which hides the key from a
//! glance and protects nothing. What protects it are the permissions, so they are checked.

use std::fs::File;
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::{env, fmt};

use base64::{Engine, engine::general_purpose::STANDARD};
use rustix::fs::{CWD, Mode, OFlags, openat};

#[path = "../../config_folder.rs"]
mod config_folder;

fn key_folder(home: &Path) -> Result<PathBuf, KeyUnavailable> {
    let settings = config_folder::settings(home).map_err(|_| KeyUnavailable)?;
    Ok(settings.join("keys"))
}

const PERMISSION_BITS: u32 = 0o7777;

fn find_config_home() -> Option<PathBuf> {
    let configured = env::var_os("XDG_CONFIG_HOME").filter(|path| !path.is_empty());
    configured
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(env::var_os("HOME")?).join(".config")))
}

fn is_private(file: &File, permissions: u32) -> io::Result<bool> {
    let about = file.metadata()?;
    let is_ours = about.uid() == rustix::process::getuid().as_raw();
    Ok(is_ours && about.mode() & PERMISSION_BITS == permissions)
}

fn read_private(folder: &Path, name: &str) -> Option<Vec<u8>> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut encoded = Vec::new();

    let folder = openat(CWD, folder, flags | OFlags::DIRECTORY, Mode::empty()).ok()?;
    let folder = File::from(folder);
    // Without NONBLOCK, a pipe in its place would hold GRUVE up for ever.
    let file = openat(&folder, name, flags | OFlags::NONBLOCK, Mode::empty()).ok()?;
    let mut file = File::from(file);

    let is_safe = is_private(&folder, 0o700).ok()?
        && is_private(&file, 0o600).ok()?
        && file.metadata().ok()?.is_file();
    if !is_safe {
        return None;
    }

    file.read_to_end(&mut encoded).ok()?;
    Some(encoded)
}

fn decode(encoded: &[u8]) -> Option<String> {
    let once = STANDARD.decode(encoded).ok()?;
    let key = String::from_utf8(STANDARD.decode(once).ok()?).ok()?;
    // A sign-in that was stored whole, as JSON, is no key.
    let is_key = !key.is_empty()
        && !key.starts_with(['{', '[', '"'])
        && key.bytes().all(|byte| byte.is_ascii_graphic());
    is_key.then_some(key)
}

/// A key for the service. It cannot be printed.
#[derive(Clone)]
pub struct Key(String);

impl Key {
    pub fn new(key: String) -> Self {
        Self(key)
    }

    /// The key that the person has stored for OpenRouter.
    pub fn load() -> Result<Self, KeyUnavailable> {
        let folder = key_folder(&find_config_home().ok_or(KeyUnavailable)?)?;
        Self::load_from(&folder)
    }

    fn load_from(folder: &Path) -> Result<Self, KeyUnavailable> {
        read_private(folder, "openrouter.b64")
            .and_then(|encoded| decode(&encoded))
            .map(Self)
            .ok_or(KeyUnavailable)
    }

    pub(crate) fn reveal(&self) -> &str {
        &self.0
    }
}

/// There is no stored key, or others could have read or changed it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyUnavailable;

impl fmt::Display for KeyUnavailable {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str("no usable OpenRouter key is stored; sign in to OpenRouter again")
    }
}

impl std::error::Error for KeyUnavailable {}

#[cfg(test)]
mod tests {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;

    fn make_private_folder() -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        fs::set_permissions(folder.path(), Permissions::from_mode(0o700)).unwrap();
        folder
    }

    fn store(contents: &[u8]) -> tempfile::TempDir {
        let folder = make_private_folder();
        let file = folder.path().join("openrouter.b64");
        fs::write(&file, contents).unwrap();
        fs::set_permissions(&file, Permissions::from_mode(0o600)).unwrap();
        folder
    }

    fn encode_twice(key: &str) -> Vec<u8> {
        STANDARD.encode(STANDARD.encode(key)).into_bytes()
    }

    #[test]
    fn the_complete_store_moves_as_one() {
        let root = make_private_folder();
        let old = root.path().join("bnuuy-stt");
        let new = root.path().join("gruve");
        assert_eq!(key_folder(root.path()).unwrap(), new.join("keys"));
        let custom = root.path().join("dotfiles");
        fs::create_dir(&custom).unwrap();
        symlink(&custom, &old).unwrap();
        assert_eq!(key_folder(root.path()).unwrap(), old.join("keys"));
        fs::remove_file(&old).unwrap();
        fs::create_dir(&old).unwrap();
        assert_eq!(key_folder(root.path()).unwrap(), old.join("keys"));
        fs::rename(&old, &new).unwrap();
        symlink(&new, &old).unwrap();
        assert_eq!(key_folder(root.path()).unwrap(), new.join("keys"));
    }

    #[test]
    fn two_key_stores_are_never_resolved_by_preference() {
        let root = make_private_folder();
        for name in ["bnuuy-stt", "gruve"] {
            fs::create_dir_all(root.path().join(name).join("keys")).unwrap();
        }
        assert_eq!(key_folder(root.path()), Err(KeyUnavailable));
    }

    #[test]
    fn a_stored_key_is_read() {
        let folder = store(&encode_twice("invented-key"));
        let key = Key::load_from(folder.path()).ok().unwrap();
        assert_eq!(key.reveal(), "invented-key");
    }

    #[test]
    fn a_key_that_others_can_read_is_refused() {
        let folder = store(&encode_twice("invented-key"));
        let file = folder.path().join("openrouter.b64");
        fs::set_permissions(&file, Permissions::from_mode(0o640)).unwrap();
        assert!(Key::load_from(folder.path()).is_err());

        fs::set_permissions(&file, Permissions::from_mode(0o600)).unwrap();
        fs::set_permissions(folder.path(), Permissions::from_mode(0o755)).unwrap();
        assert!(Key::load_from(folder.path()).is_err());
    }

    #[test]
    fn a_link_in_place_of_the_key_is_refused() {
        let elsewhere = store(&encode_twice("invented-key"));
        let folder = make_private_folder();
        let link = folder.path().join("openrouter.b64");
        symlink(elsewhere.path().join("openrouter.b64"), link).unwrap();
        assert!(Key::load_from(folder.path()).is_err());
    }

    #[test]
    fn what_is_no_key_is_refused() {
        for contents in [
            b"".to_vec(),
            b"invented-key".to_vec(),
            encode_twice("two words"),
            encode_twice(r#"{"key":"invented-key"}"#),
        ] {
            assert!(Key::load_from(store(&contents).path()).is_err());
        }
    }
}
