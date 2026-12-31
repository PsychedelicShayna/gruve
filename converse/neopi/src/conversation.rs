//! Remembers which session file holds the current conversation.
//!
//! NeoPi's own `--continue` is not enough. It passes over a session without messages, so a
//! restart right after "fresh conversation" would bring the old one back. It also passes over
//! a session that another process holds, and silently begins an empty one.

use std::fs::{self, DirBuilder};
use std::io::ErrorKind;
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

    /// The session file to go on with, if there is one. A note that cannot be read is an error:
    /// going on without it would silently lose the conversation.
    pub fn find_current(&self) -> anyhow::Result<Option<PathBuf>> {
        let note = self.note();
        let file = match fs::read_to_string(&note) {
            Ok(file) => PathBuf::from(file),
            Err(why) if why.kind() == ErrorKind::NotFound => return Ok(None),
            Err(why) => return Err(why).with_context(|| format!("reading {}", note.display())),
        };

        let exists = file
            .try_exists()
            .with_context(|| format!("looking for {}", file.display()))?;
        Ok(exists.then_some(file))
    }

    /// The session file that the note names, whether NeoPi has written it yet or not. A session
    /// without a message has no file.
    pub fn find_noted(&self) -> Option<PathBuf> {
        let file = fs::read_to_string(self.note()).ok()?;
        (!file.is_empty()).then(|| PathBuf::from(file))
    }

    /// Written beside the old note and then renamed, so that a crash leaves one of the two.
    pub fn remember(&self, session_file: &str) -> anyhow::Result<()> {
        let draft = self.folder.join("current.new");
        fs::write(&draft, session_file)
            .and_then(|()| fs::rename(&draft, self.note()))
            .context("noting the current conversation")
    }

    fn wish(&self) -> PathBuf {
        self.folder.join("next")
    }

    /// The next change of session opens this older file instead of an empty session. Without a
    /// file, it opens an empty one again. The wish is on disk, because the change can wait for
    /// the next order, and GRUVE may restart before that.
    pub fn open_next(&self, session_file: Option<&Path>) -> anyhow::Result<()> {
        let wish = self.wish();
        let Some(file) = session_file else {
            return match fs::remove_file(&wish) {
                Err(why) if why.kind() != ErrorKind::NotFound => {
                    Err(why).with_context(|| format!("removing {}", wish.display()))
                }
                _ => Ok(()),
            };
        };
        let draft = self.folder.join("next.new");
        fs::write(&draft, file.as_os_str().as_encoded_bytes())
            .and_then(|()| fs::rename(&draft, &wish))
            .context("noting the conversation to open")
    }

    /// The older session file to open at the next change, if it is still there. NeoPi would
    /// begin an empty session under the name of a file that is gone.
    pub fn find_next(&self) -> Option<PathBuf> {
        let file = PathBuf::from(fs::read_to_string(self.wish()).ok()?);
        file.is_file().then_some(file)
    }
}
