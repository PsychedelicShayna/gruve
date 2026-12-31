//! Where a conversation keeps its files.

use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder};
use std::io::{self, ErrorKind};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use anyhow::Context;

#[path = "../../../core/config_folder.rs"]
mod config_folder;

/// Keep the control socket stable for already-running listeners.
const DICTATION: &str = "bnuuy-stt/control.sock";
/// Below the runtime folder, with one folder per start.
const UNDECIDED: &str = "converse";

/// Where a conversation keeps its own things. Two of them must never share a place, because both have
/// an order 1.
#[derive(Clone, Debug)]
pub struct Start {
    pub disk: PathBuf,
    /// In memory, for speech that is not yet known to be meant for the assistant.
    pub undecided: PathBuf,
}

#[derive(Clone, Debug)]
pub struct Folders {
    /// Only a named profile or a test overrides the regular settings.
    settings: Option<PathBuf>,
    /// On disk.
    state: PathBuf,
    /// In memory, and private to the person.
    runtime: PathBuf,
    /// All profiles use the same microphone and must share the service lock.
    lock: PathBuf,
    /// The control socket of the dictation service.
    dictation: PathBuf,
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
            settings: None,
            state: find_folder("XDG_STATE_HOME", ".local/state")?.join("gruve/converse"),
            runtime: Path::new(&runtime).join("gruve"),
            lock: Path::new(&runtime).join("gruve/converse.lock"),
            dictation: Path::new(&runtime).join(DICTATION),
        })
    }

    /// Resolve the default only on startup. A conflict must not interfere
    /// with stopping a running service or using an independent profile.
    pub fn settings(&self) -> anyhow::Result<PathBuf> {
        if let Some(path) = &self.settings {
            return Ok(path.clone());
        }
        let config = find_folder("XDG_CONFIG_HOME", ".config")?;
        Ok(config_folder::settings(&config)?.join("config.toml"))
    }

    /// A separate control endpoint, configuration and conversation history. The
    /// dictation service and the single-instance lock still belong to the desktop.
    pub fn profile(mut self, name: &str) -> anyhow::Result<Self> {
        anyhow::ensure!(
            (1..=24).contains(&name.len())
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')),
            "profile must be 1 to 24 letters, digits, underscores or hyphens"
        );
        self.settings = Some(
            find_folder("XDG_CONFIG_HOME", ".config")?
                .join("gruve/converse")
                .join(format!("{name}.toml")),
        );
        self.runtime = self.runtime.join("profiles").join(name);
        self.state = self.state.join("profiles").join(name);
        Ok(self)
    }

    pub fn create(&self) -> anyhow::Result<()> {
        make_private_folder(&self.starts())?;
        make_private_folder(&self.runtime.join(UNDECIDED))?;
        make_private_folder(&self.empty())
    }

    /// A listener check has no conversation, saved audio, or state directory.
    pub(crate) fn create_runtime(&self) -> anyhow::Result<()> {
        make_private_folder(&self.runtime)
    }

    pub fn socket(&self) -> PathBuf {
        self.runtime.join("converse.sock")
    }

    /// Where the listener's program answers.
    pub fn listener(&self) -> PathBuf {
        self.runtime.join("converse-listener.sock")
    }

    pub fn dictation(&self) -> PathBuf {
        self.dictation.clone()
    }

    /// Whoever holds the lock on this file is the only service.
    pub fn lock(&self) -> PathBuf {
        self.lock.clone()
    }

    /// The assistant works here, so that no project's settings apply to it.
    pub fn empty(&self) -> PathBuf {
        self.runtime.join("converse-empty")
    }

    /// NeoPi can restore the original cwd on resume, even with an explicit
    /// launch cwd. Expose only the profile's discovery inputs there. Never
    /// replace a local setting, another project's agent or an existing link.
    pub(crate) fn connect_profile(&self, profile: &Path) -> anyhow::Result<()> {
        Self::link_project(
            profile,
            &self.empty().join(".omp"),
            &["agents", "skills", "config.yml", "mcp.json"],
        )
    }

    /// A fixed cwd lets NeoPi see the same project-scoped persona on resume.
    /// Share the tools, but never write Live settings through the operator's links.
    pub(crate) fn live_project(&self, profile: &Path) -> anyhow::Result<PathBuf> {
        let folder = self.runtime.join("live-project");
        Self::link_project(
            profile,
            &folder.join(".omp"),
            &["agents", "skills", "mcp.json"],
        )?;
        Ok(folder)
    }

    fn link_project(profile: &Path, project: &Path, items: &[&str]) -> anyhow::Result<()> {
        make_private_folder(project)?;
        anyhow::ensure!(
            project.canonicalize()? == std::path::absolute(project)?,
            "unexpected link in the voice workspace"
        );
        for &item in items {
            let source = profile.join(".omp").join(item);
            if !source.try_exists()? {
                continue;
            }
            let target = project.join(item);
            match std::os::unix::fs::symlink(std::path::absolute(&source)?, &target) {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                    // A previous release wrote its own MCP URL into this workspace.
                    if item == "mcp.json" && target.is_file() && !target.is_symlink() {
                        continue;
                    }
                    anyhow::ensure!(
                        target.canonicalize()? == source.canonicalize()?,
                        "existing voice workspace entry at {}",
                        target.display()
                    );
                }
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }

    /// What was on the screen for a moment. It is deleted as soon as nobody needs it.
    pub fn pictures(&self) -> PathBuf {
        self.runtime.join("converse-pictures")
    }

    /// Makes the folder for pictures anew. After a crash, some may still lie in it.
    pub fn clear_pictures(&self) -> anyhow::Result<()> {
        let pictures = self.pictures();
        if pictures.exists() {
            fs::remove_dir_all(&pictures).context("deleting old pictures")?;
        }
        make_private_folder(&pictures)
    }

    fn starts(&self) -> PathBuf {
        self.state.join("starts")
    }

    fn find_start(&self, name: &OsStr) -> Start {
        Start {
            disk: self.starts().join(name),
            undecided: self.runtime.join(UNDECIDED).join(name),
        }
    }

    /// The names, oldest first.
    fn list_starts(&self) -> io::Result<Vec<OsString>> {
        let names = fs::read_dir(self.starts())?.map(|entry| Ok(entry?.file_name()));
        let mut names = names.collect::<io::Result<Vec<_>>>()?;
        names.sort();
        Ok(names)
    }

    /// The conversation that goes on with every start of the service.
    pub fn open_conversation(&self) -> anyhow::Result<Start> {
        let starts = self.list_starts().context("listing the conversations")?;
        match starts.last() {
            Some(newest) => Ok(self.find_start(newest)),
            None => self.begin_start(),
        }
    }

    /// The same one, for somebody who only reads. Nothing is created.
    pub fn find_conversation(&self) -> Option<Start> {
        let starts = self.list_starts().ok()?;
        Some(self.find_start(starts.last()?))
    }

    /// Before the machine could restore itself, every start had a folder of its own.
    pub fn find_earlier_starts(&self) -> io::Result<Vec<Start>> {
        let starts = self.list_starts()?;
        let before = starts.split_last().map_or(&[][..], |(_, before)| before);
        Ok(before.iter().map(|name| self.find_start(name)).collect())
    }

    pub(crate) fn begin_start(&self) -> anyhow::Result<Start> {
        let now = jiff::Timestamp::now().strftime("%Y-%m-%dT%H-%M-%S");
        let mut name = now.to_string();
        // The clock may have been set back, so a name can be taken.
        for number in 2.. {
            let start = self.find_start(name.as_ref());
            match DirBuilder::new().mode(0o700).create(&start.disk) {
                Ok(()) => return Ok(start),
                Err(why) if why.kind() == ErrorKind::AlreadyExists => {}
                Err(why) => {
                    return Err(why).with_context(|| format!("creating {}", start.disk.display()));
                }
            }
            name = format!("{now}-{number}");
        }
        unreachable!("there is always another number")
    }
}

#[cfg(test)]
impl Folders {
    /// Everything below one temporary folder.
    pub fn below(folder: &Path) -> Folders {
        let folders = Folders {
            settings: Some(folder.join("config.toml")),
            state: folder.join("state"),
            runtime: folder.join("run"),
            lock: folder.join("run/converse.lock"),
            dictation: folder.join(DICTATION),
        };
        folders.create().unwrap();
        folders
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resumed_workspace_discovers_local_agents_and_preserves_existing_files() {
        let root = tempfile::tempdir().unwrap();
        let folders = Folders::below(root.path());
        let project = root.path().join("voice");
        let config = project.join(".omp");
        let old = folders.empty().join(".omp");
        make_private_folder(&config.join("agents")).unwrap();
        make_private_folder(&old).unwrap();
        fs::write(config.join("config.yml"), "modelRoles: {}").unwrap();
        fs::write(config.join("mcp.json"), "{}").unwrap();
        fs::write(old.join("mcp.json"), "previous").unwrap();
        folders.connect_profile(&project).unwrap();
        folders.connect_profile(&project).unwrap();
        assert_eq!(
            old.join("agents").canonicalize().unwrap(),
            config.join("agents")
        );
        assert_eq!(
            fs::read_to_string(old.join("mcp.json")).unwrap(),
            "previous"
        );
        assert_eq!(
            fs::read_to_string(old.join("config.yml")).unwrap(),
            "modelRoles: {}"
        );
        make_private_folder(&old.join("skills")).unwrap();
        make_private_folder(&config.join("skills")).unwrap();
        assert!(folders.connect_profile(&project).is_err());
    }

    #[test]
    fn two_starts_never_share_a_folder() {
        let folder = tempfile::tempdir().unwrap();
        let folders = Folders::below(folder.path());
        // Within the same second, as after a clock was set back.
        let starts: Vec<_> = (0..3).map(|_| folders.begin_start().unwrap()).collect();
        for (place, start) in starts.iter().enumerate() {
            for other in &starts[place + 1..] {
                assert_ne!(start.disk, other.disk);
                assert_ne!(start.undecided, other.undecided);
            }
        }
    }
}
