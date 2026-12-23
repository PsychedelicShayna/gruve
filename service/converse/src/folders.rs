//! Where a conversation keeps its files.

use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use anyhow::Context;

/// GRUVE's settings are still in the folder that dictation had before it became part of GRUVE.
const SETTINGS: &str = "bnuuy-stt/config.toml";

#[derive(Clone, Debug)]
pub struct Folders {
    /// The settings file of GRUVE.
    pub settings: PathBuf,
    /// On disk.
    state: PathBuf,
    /// In memory, and private to the person.
    runtime: PathBuf,
}

fn find_folder(variable: &str, below_home: &str) -> anyhow::Result<PathBuf> {
    if let Some(folder) = std::env::var_os(variable).filter(|folder| !folder.is_empty()) {
        return Ok(folder.into());
    }
    let home = std::env::home_dir().context("there is no home folder")?;
    Ok(home.join(below_home))
}

fn make_private_folder(path: &Path) -> anyhow::Result<()> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .with_context(|| format!("creating {}", path.display()))
}

impl Folders {
    pub fn find() -> anyhow::Result<Folders> {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR is not set")?;
        Ok(Folders {
            settings: find_folder("XDG_CONFIG_HOME", ".config")?.join(SETTINGS),
            state: find_folder("XDG_STATE_HOME", ".local/state")?.join("gruve/converse"),
            runtime: PathBuf::from(runtime).join("gruve"),
        })
    }

    pub fn create(&self) -> anyhow::Result<()> {
        make_private_folder(&self.starts())?;
        make_private_folder(&self.runtime)?;
        make_private_folder(&self.empty())
    }

    pub fn socket(&self) -> PathBuf {
        self.runtime.join("converse.sock")
    }

    /// Whoever holds the lock on this file is the only service.
    pub fn lock(&self) -> PathBuf {
        self.runtime.join("converse.lock")
    }

    /// For speech that is not yet known to be meant for the assistant.
    pub fn undecided(&self) -> PathBuf {
        self.runtime.join("converse")
    }

    /// The assistant works here, so that no project's settings apply to it.
    pub fn empty(&self) -> PathBuf {
        self.runtime.join("converse-empty")
    }

    fn starts(&self) -> PathBuf {
        self.state.join("starts")
    }

    /// The folders of earlier starts, oldest first.
    pub fn find_earlier_starts(&self) -> io::Result<Vec<PathBuf>> {
        let entries = fs::read_dir(self.starts())?;
        let mut starts: Vec<_> = entries
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<io::Result<_>>()?;
        starts.sort();
        Ok(starts)
    }

    /// Temporary: the numbers of orders begin at 1 with every start, so each start needs a
    /// folder of its own. This ends when the machine can restore itself.
    pub fn begin_start(&self) -> anyhow::Result<PathBuf> {
        let now = jiff::Timestamp::now().strftime("%Y-%m-%dT%H-%M-%S.%3f");
        let start = self.starts().join(now.to_string());
        make_private_folder(&start)?;
        Ok(start)
    }
}
