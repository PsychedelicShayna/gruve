//! Remembers which session file holds the current conversation.
//!
//! NeoPi's own `--continue` is not enough. It passes over a session without messages, so a
//! restart right after "fresh conversation" would bring the old one back. It also passes over
//! a session that another process holds, and silently begins an empty one.

use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use anyhow::Context;

#[derive(Clone, Debug)]
pub struct Conversation {
    folder: PathBuf,
}

impl Conversation {
    /// `folder` belongs to one assistant alone. It is created if it does not exist.
    pub fn in_folder(folder: impl Into<PathBuf>) -> anyhow::Result<Self> {
        // NeoPi runs in another folder, so a relative path would mean two places.
        let folder = std::path::absolute(folder.into())?;
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&folder)
            .with_context(|| format!("creating {}", folder.display()))?;
        Ok(Self { folder })
    }

    pub(crate) fn folder(&self) -> &Path {
        &self.folder
    }

    fn note(&self) -> PathBuf {
        self.folder.join("current")
    }

    /// The session file to go on with, if there is one.
    pub fn find_current(&self) -> Option<PathBuf> {
        let file = PathBuf::from(fs::read_to_string(self.note()).ok()?);
        file.is_file().then_some(file)
    }

    /// Written beside the old note and then renamed, so that a crash leaves one of the two.
    pub(crate) fn remember(&self, session_file: &str) -> anyhow::Result<()> {
        let draft = self.folder.join("current.new");
        fs::write(&draft, session_file)
            .and_then(|()| fs::rename(&draft, self.note()))
            .context("noting the current conversation")
    }
}
