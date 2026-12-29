//! Part keep, the browser's life: starting the program, noticing that it died, and leaving nothing behind.
//!
//! The spine built what is here so that a page can be shown at all. skeleton: the part adds the handshake, the limit on
//! restarts, and the proof that no process and no folder is left, also after a kill.

use std::fs::DirBuilder;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::process::Child;
use tokio::signal::unix::{SignalKind, signal};

use super::cdp::Session;
use super::{Browser, Setup, keep, launch};

/// How every folder of a private browser begins, so that nothing else is ever removed.
const FOLDER: &str = "gruve-canvas-pages-";
/// How long the program gets to leave by itself before it is killed.
const LEAVE: Duration = Duration::from_secs(3);
/// How often the program may die in one run before the pages stay stopped. skeleton: not counted yet.
pub const RESTARTS: u32 = 3;

struct Process {
    session: Session,
    /// `None` for a browser that a test plays.
    child: Option<Child>,
    profile: Option<PathBuf>,
}

/// The browser program of this canvas, if it runs.
#[derive(Default)]
pub struct Life {
    process: tokio::sync::Mutex<Option<Process>>,
}

impl Life {
    /// The conversation with the browser, which is started if it is not running. The error is for the caption.
    pub async fn session(&self, browser: &Browser, setup: &Setup) -> Result<Session, String> {
        let mut process = self.process.lock().await;
        if let Some(running) = process.as_ref().filter(|running| !running.session.is_closed()) {
            return Ok(running.session.clone());
        }
        if let Some(dead) = process.take() {
            bury(dead).await;
        }
        let profile = profile().map_err(|e| format!("no folder for the browser: {e}"))?;
        let started = launch::start(&setup.program, &profile).map_err(|e| format!("{e:#}"));
        let (session, child) = match started {
            Ok(started) => started,
            Err(problem) => {
                remove(&profile);
                return Err(problem);
            }
        };
        let running = Process { session: session.clone(), child: Some(child), profile: Some(profile) };
        // Part keep: what the browser as a whole is denied, before any page exists.
        let guarded = keep::guard(browser, &session).await;
        *process = Some(running);
        guarded.map(|()| session).map_err(|problem| problem.to_string())
    }

    /// Ends the program and removes its folder. Does nothing if there is none.
    pub async fn end(&self) {
        if let Some(running) = self.process.lock().await.take() {
            bury(running).await;
        }
    }

    /// Lets a test play the browser.
    #[cfg(test)]
    pub fn play(&self, session: Session) {
        *self.process.try_lock().unwrap() = Some(Process { session, child: None, profile: None });
    }
}

/// Closes the pipe, waits for the program to leave, kills it if it does not, and removes its folder.
async fn bury(mut process: Process) {
    process.session.close();
    if let Some(child) = &mut process.child
        && tokio::time::timeout(LEAVE, child.wait()).await.is_err()
    {
        let _ = child.kill().await;
    }
    if let Some(profile) = &process.profile {
        remove(profile);
    }
}

/// A new folder that only this person can read, for one run of the browser.
pub fn profile() -> std::io::Result<PathBuf> {
    let name = format!("{FOLDER}{}-{}", std::process::id(), super::secret()?);
    let path = std::env::temp_dir().join(name);
    DirBuilder::new().mode(0o700).create(&path)?;
    Ok(path)
}

/// Removes a folder that [`profile`] made, and nothing else.
fn remove(profile: &Path) {
    let ours = profile.file_name().and_then(|name| name.to_str()).is_some_and(|name| name.starts_with(FOLDER));
    if ours {
        let _ = std::fs::remove_dir_all(profile);
    }
}

/// Waits until the canvas is asked to end the polite way, so that it can end the browser first. Without pages it never
/// returns, and the canvas ends as it always did.
pub async fn asked_to_end(browser: &Browser) {
    match signal(SignalKind::terminate()) {
        Ok(mut asked) if browser.on() => drop(asked.recv().await),
        _ => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn a_profile_folder_is_private_and_only_such_a_folder_is_removed() {
        let folder = profile().unwrap();
        assert_eq!(std::fs::metadata(&folder).unwrap().permissions().mode() & 0o777, 0o700);
        std::fs::write(folder.join("Cookies"), "kept").unwrap();
        remove(&folder);
        assert!(!folder.exists());
        // Any other folder stays, whatever asks.
        let other = std::env::temp_dir().join(format!("other-{}", super::super::secret().unwrap()));
        std::fs::create_dir(&other).unwrap();
        remove(&other);
        assert!(other.exists());
        std::fs::remove_dir(&other).unwrap();
    }
}
