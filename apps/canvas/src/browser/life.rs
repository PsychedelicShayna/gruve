//! Part keep, the browser's life: starting the program, knowing that it is a browser, noticing that it died, and
//! leaving nothing behind.
//!
//! A program that was started has to say what it is before it is given anything to do. One that dies is started again
//! at the next reveal, but only [`RESTARTS`] times in one run: after that the pages stay stopped and say why. When the
//! canvas ends, the program is ended first and its folder removed. A canvas that is killed cannot do that, so a small
//! watcher beside it does: it holds the other end of a pipe that closes when the canvas is gone, however it went.

use std::fs::DirBuilder;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::time::Duration;

use serde_json::json;
use tokio::process::{Child, ChildStdin, Command};
use tokio::signal::unix::{SignalKind, signal};

use super::cdp::{Problem, Session};
use super::{Browser, Setup, Stage, Who, keep, launch};

/// How every folder of a private browser begins, so that nothing else is ever removed.
const FOLDER: &str = "gruve-canvas-pages-";
/// How long the program gets to leave by itself before it is killed.
const LEAVE: Duration = Duration::from_secs(3);
/// How long a program gets to say that it is a browser.
const GREETING: Duration = Duration::from_secs(10);
/// How often the program may die, or fail to start, in one run before the pages stay stopped.
pub const RESTARTS: u32 = 3;

/// What the watcher runs: `$1` is the folder. It waits until nothing can be written to it any more, which is when the
/// canvas is gone. A canvas that ended in order has removed the folder itself, and then there is nothing to do.
/// Otherwise it ends every process that was started on this very folder, which only this browser and its helpers
/// were, and removes the folder, but only one that is named as ours are. A browser that is ending writes once more
/// into its folder, so the folder has to stay away for a while before the watcher believes it.
const WATCH: &str = r#"trap '' INT TERM HUP
folder=$1
cat >/dev/null
[ -d "$folder" ] || exit 0
case "$folder" in */gruve-canvas-pages-*) ;; *) exit 0 ;; esac
n=0
while [ "$n" -lt 8 ]; do
  running=$(grep -lzxF -- "--user-data-dir=$folder" /proc/[0-9]*/cmdline 2>/dev/null)
  [ -n "$running" ] || break
  for file in $running; do
    pid=${file#/proc/}
    if [ "$n" -lt 3 ]; then kill "${pid%/cmdline}"; else kill -9 "${pid%/cmdline}"; fi
  done
  n=$((n + 1))
  sleep 1
done
n=0
while [ "$n" -lt 10 ]; do
  rm -rf -- "$folder"
  sleep 1
  [ -d "$folder" ] || { sleep 1; [ -d "$folder" ] || exit 0; }
  n=$((n + 1))
done
exit 1"#;

struct Process {
    session: Session,
    /// `None` for a browser that a test plays.
    child: Option<Child>,
    profile: Option<PathBuf>,
    /// Set before it is ended on purpose, so that its end is not taken for a death.
    left: Arc<AtomicBool>,
    /// The watcher and the pipe it waits on. Dropping the pipe is what it waits for.
    watcher: Option<(Child, ChildStdin)>,
}

impl Process {
    fn played(session: Session) -> Self {
        Self { session, child: None, profile: None, left: Arc::default(), watcher: None }
    }
}

/// The browser program of this canvas, if it runs.
#[derive(Default)]
pub struct Life {
    process: tokio::sync::Mutex<Option<Process>>,
    /// How often the program died or did not start in this run.
    deaths: AtomicU32,
    /// The canvas is leaving: nothing is started any more.
    ended: AtomicBool,
    /// The browsers the next starts get, played by a test.
    #[cfg(test)]
    next: std::sync::Mutex<std::collections::VecDeque<Session>>,
    /// A played browser of another part opens its tabs without the rule of `keep`.
    #[cfg(test)]
    plain: AtomicBool,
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
        if self.ended.load(Relaxed) {
            return Err("the canvas is ending".to_owned());
        }
        if self.deaths.load(Relaxed) >= RESTARTS {
            return Err(gave_up());
        }
        let running = match self.begin(setup).await {
            Ok(running) => running,
            Err(problem) => {
                self.deaths.fetch_add(1, Relaxed);
                return Err(problem);
            }
        };
        // First what it is, then what the browser as a whole is denied, before any page exists.
        let mut ready = greet(&running.session, &setup.program, GREETING).await;
        if ready.is_ok() {
            ready = keep::guard(browser, &running.session).await.map_err(|problem| problem.to_string());
        }
        if let Err(problem) = ready {
            bury(running).await;
            self.deaths.fetch_add(1, Relaxed);
            return Err(problem);
        }
        let session = running.session.clone();
        mind(browser, session.clone(), running.left.clone());
        *process = Some(running);
        Ok(session)
    }

    /// Starts the program on a new folder, with its watcher.
    async fn begin(&self, setup: &Setup) -> Result<Process, String> {
        #[cfg(test)]
        if let Some(session) = self.next.lock().unwrap().pop_front() {
            return Ok(Process::played(session));
        }
        let profile = profile().map_err(|e| format!("no folder for the browser: {e}"))?;
        match launch::start(&setup.program, &profile) {
            Ok((session, child)) => {
                let watcher = watch(&profile);
                Ok(Process { session, child: Some(child), profile: Some(profile), left: Arc::default(), watcher })
            }
            Err(problem) => {
                remove(&profile);
                Err(format!("{problem:#}"))
            }
        }
    }

    /// The program died without being asked to. What was shown is covered, because nothing stands behind it any more,
    /// and after the last allowed death the pages say that they stay stopped.
    fn died(&self, browser: &Browser) {
        let deaths = self.deaths.fetch_add(1, Relaxed) + 1;
        let _ = browser.cover(Who::Anyone, None);
        browser.change_all(|page| {
            if deaths >= RESTARTS {
                page.stage = Stage::Stopped(gave_up());
            } else if matches!(page.stage, Stage::Open | Stage::Loading) {
                (page.stage, page.note) = (Stage::Asleep, Some("the browser stopped".to_owned()));
            }
        });
    }

    /// Ends the program and removes its folder, and starts none after that. Does nothing more if there is none.
    pub async fn end(&self) {
        self.ended.store(true, Relaxed);
        if let Some(running) = self.process.lock().await.take() {
            bury(running).await;
        }
    }

    /// Lets a test play the browser that runs already.
    #[cfg(test)]
    pub fn play(&self, session: Session) {
        self.plain.store(true, Relaxed);
        *self.process.try_lock().unwrap() = Some(Process::played(session));
    }

    /// Lets a test play the browser that the next start gets, from its first word on.
    #[cfg(test)]
    pub fn play_next(&self, session: Session) {
        self.next.lock().unwrap().push_back(session);
    }

    /// From now on a played browser is asked for the rule of `keep` as a real one is.
    #[cfg(test)]
    pub fn play_rules(&self) {
        self.plain.store(false, Relaxed);
    }

    #[cfg(test)]
    pub fn plain(&self) -> bool {
        self.plain.load(Relaxed)
    }
}

/// Why nothing is started any more.
fn gave_up() -> String {
    format!("the browser stopped {RESTARTS} times, so it stays stopped until the canvas is started again")
}

/// Asks the program what it is. Only a browser answers, and the error says in plain words what happened instead.
async fn greet(session: &Session, program: &Path, patience: Duration) -> Result<(), String> {
    let program = program.display();
    match session.call_within("Browser.getVersion", json!({}), patience).await {
        Ok(version) if version["product"].is_string() => Ok(()),
        Ok(_) => Err(format!("{program} answered, but not as a browser does")),
        Err(Problem::Closed) => {
            Err(format!("{program} ended at once: it did not start, or it is no browser that can be led over a pipe"))
        }
        Err(Problem::Late(_)) => {
            Err(format!("{program} did not answer as a browser does within {} seconds", patience.as_secs()))
        }
        Err(Problem::Refused(why)) => Err(format!("{program} would not say what it is: {why}")),
    }
}

/// Waits for the end of this browser. If nobody asked for it, the pages are told, and what the dead program left is
/// removed at once and not only when the next one starts.
fn mind(browser: &Browser, session: Session, left: Arc<AtomicBool>) {
    let browser = browser.handle();
    tokio::spawn(async move {
        session.closed().await;
        if left.load(Relaxed) {
            return;
        }
        browser.life.died(&browser);
        let mut process = browser.life.process.lock().await;
        if let Some(dead) = process.take_if(|running| running.session.is_closed()) {
            bury(dead).await;
        }
    });
}

/// Starts the watcher for one browser. It is in a group of its own and deaf to the signals that end a canvas, so that
/// what ends the canvas does not end it too.
fn watch(profile: &Path) -> Option<(Child, ChildStdin)> {
    let mut watcher = Command::new("sh")
        .args(["-c", WATCH, "sh"])
        .arg(profile)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .ok()?;
    let pipe = watcher.stdin.take()?;
    Some((watcher, pipe))
}

/// Closes the pipe, waits for the program to leave, kills it if it does not, and removes its folder. The watcher is let
/// go last: it finds the folder gone and leaves.
async fn bury(mut process: Process) {
    process.left.store(true, Relaxed);
    process.session.close();
    if let Some(child) = &mut process.child
        && tokio::time::timeout(LEAVE, child.wait()).await.is_err()
    {
        let _ = child.kill().await;
    }
    if let Some(profile) = &process.profile {
        remove(profile);
        // A helper of the browser may write once more while it leaves, and so bring the folder back.
        for _ in 0..3 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            remove(profile);
        }
    }
    if let Some((mut watcher, pipe)) = process.watcher.take() {
        drop(pipe);
        let _ = tokio::time::timeout(LEAVE, watcher.wait()).await;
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

    use super::super::cdp::play::{Peer, played};
    use super::super::tests::{on, window};
    use super::super::{Frame, SIZE};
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

    /// What the canvas was started with. A played browser never looks at the program.
    fn setup(program: &str) -> Setup {
        Setup { program: program.into(), sites: vec![crate::browser::site("docs=https://docs.example/start").unwrap()] }
    }

    /// Plays a browser from its first word to the end of what `keep::guard` asks.
    async fn starts(peer: &mut Peer) {
        let (id, _) = peer.expect("Browser.getVersion").await;
        peer.reply(id, json!({"product": "Played/1.0", "protocolVersion": "1.3"})).await;
        loop {
            let command = peer.next().await.expect("the session went away");
            peer.reply(command["id"].as_u64().unwrap(), json!({})).await;
            if command["method"] == "Target.setDiscoverTargets" {
                return;
            }
        }
    }

    /// A folder that goes with the test, also when the test fails before the folder was removed.
    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            remove(&self.0);
        }
    }

    /// Waits for what a task does a moment later.
    async fn soon(mut done: impl FnMut() -> bool) {
        for _ in 0..400 {
            if done() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("it never happened");
    }

    #[tokio::test]
    async fn a_started_program_says_what_it_is_before_it_is_given_anything_to_do() {
        let (browser, _) = on();
        let (session, mut peer) = played();
        browser.life.end().await;
        browser.life.ended.store(false, Relaxed);
        browser.life.play_next(session);
        let plays = async {
            let (id, _) = peer.expect("Browser.getVersion").await;
            // Nothing else is asked until it has answered.
            let meanwhile = tokio::time::timeout(Duration::from_millis(60), peer.next()).await;
            assert!(meanwhile.is_err(), "asked before it said what it is: {meanwhile:?}");
            peer.reply(id, json!({"product": "Played/1.0"})).await;
            let (id, _) = peer.expect("Browser.setDownloadBehavior").await;
            peer.send(json!({"id": id, "error": {"message": "Not supported"}})).await;
        };
        let setup = setup("unused");
        let (started, ()) = tokio::join!(browser.life.session(&browser, &setup), plays);
        // A browser that cannot be denied what it must be denied is ended again, and that counts.
        assert_eq!(started.err().as_deref(), Some("the browser refused: Not supported"));
        assert_eq!(peer.next().await, None);
        assert_eq!(browser.life.deaths.load(Relaxed), 1);
    }

    #[tokio::test]
    async fn what_is_no_browser_is_told_apart_in_plain_words() {
        let program = Path::new("some-program");
        let (session, mut peer) = played();
        let plays = async {
            let (id, _) = peer.expect("Browser.getVersion").await;
            peer.reply(id, json!({"hello": "there"})).await;
        };
        let (said, ()) = tokio::join!(greet(&session, program, GREETING), plays);
        assert_eq!(said.err().as_deref(), Some("some-program answered, but not as a browser does"));
        let silent = greet(&session, program, Duration::from_millis(20)).await;
        assert_eq!(silent.err().as_deref(), Some("some-program did not answer as a browser does within 0 seconds"));
        drop(peer);
        session.closed().await;
        let gone = greet(&session, program, GREETING).await;
        assert!(gone.unwrap_err().starts_with("some-program ended at once"));
    }

    #[tokio::test]
    async fn a_program_that_is_no_browser_is_said_so_and_leaves_no_folder() {
        // `true` takes the browser's arguments, says nothing and ends.
        let folder = profile().unwrap();
        let _kept = Folder(folder.clone());
        let (session, child) = launch::start(Path::new("true"), &folder).unwrap();
        let watcher = watch(&folder);
        assert!(watcher.is_some());
        let process =
            Process { session, child: Some(child), profile: Some(folder.clone()), left: Arc::default(), watcher };
        let said = greet(&process.session, Path::new("true"), GREETING).await;
        assert!(said.unwrap_err().starts_with("true ended at once: it did not start, or it is no browser"));
        bury(process).await;
        assert!(!folder.exists());
        // The same through the front door, where every failed start counts, and the fourth is not tried.
        let (browser, _) = on();
        browser.life.end().await;
        browser.life.ended.store(false, Relaxed);
        for _ in 0..RESTARTS {
            let said = browser.life.session(&browser, &setup("true")).await.err();
            assert!(said.unwrap().starts_with("true ended at once"));
        }
        assert_eq!(browser.life.session(&browser, &setup("true")).await.err(), Some(gave_up()));
    }

    #[tokio::test]
    async fn after_three_deaths_the_pages_stay_stopped_and_what_was_shown_is_covered() {
        let (browser, _) = on();
        let (_viewer, _own) = window(&browser);
        browser.life.end().await;
        browser.life.ended.store(false, Relaxed);
        let (life, setup) = (&browser.life, setup("unused"));
        for death in 1..=RESTARTS {
            let (session, mut peer) = played();
            life.play_next(session);
            let (started, ()) = tokio::join!(life.session(&browser, &setup), starts(&mut peer));
            let session = started.unwrap();
            // While it runs, it is the one browser: asking again starts nothing.
            assert!(life.session(&browser, &setup).await.is_ok());
            assert!(life.next.lock().unwrap().is_empty());
            // A page is shown, and then the program dies under it.
            let still = Frame {
                page: "docs".into(),
                generation: browser.see("docs", |page| page.cover.generation).unwrap(),
                document: 1,
                n: 0,
                size: SIZE,
                live: false,
                kind: "image/jpeg",
                bytes: vec![1],
            };
            browser.change("docs", |page| (page.cover.covered, page.stage) = (false, Stage::Open)).unwrap();
            assert!(browser.show(still).is_some());
            drop(peer);
            soon(|| life.deaths.load(Relaxed) == death).await;
            assert!(session.is_closed());
            let seen = browser.see("docs", |page| (page.cover.covered, page.still.is_some(), page.stage.clone()));
            let (covered, still, stage) = seen.unwrap();
            assert!(covered && !still, "what a dead browser showed is still shown");
            if death < RESTARTS {
                assert_eq!(stage, Stage::Asleep);
                assert_eq!(
                    browser.see("docs", |page| page.note.clone()).unwrap().as_deref(),
                    Some("the browser stopped")
                );
            } else {
                assert_eq!(stage, Stage::Stopped(gave_up()));
            }
        }
        // No fourth browser is started, even if one stands ready.
        let (session, _peer) = played();
        life.play_next(session);
        assert_eq!(life.session(&browser, &setup).await.err(), Some(gave_up()));
        assert_eq!(life.next.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn an_end_that_was_asked_for_is_no_death_and_nothing_starts_after_it() {
        let (browser, _) = on();
        browser.life.end().await;
        browser.life.ended.store(false, Relaxed);
        let (session, mut peer) = played();
        browser.life.play_next(session);
        let setup = setup("unused");
        let (started, ()) = tokio::join!(browser.life.session(&browser, &setup), starts(&mut peer));
        let session = started.unwrap();
        browser.end().await;
        // The browser hears it by the end of what it reads.
        assert_eq!(peer.next().await, None);
        session.closed().await;
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(browser.life.deaths.load(Relaxed), 0);
        let (again, _peer) = played();
        browser.life.play_next(again);
        let refused = browser.life.session(&browser, &setup).await;
        assert_eq!(refused.err().as_deref(), Some("the canvas is ending"));
    }

    #[tokio::test]
    async fn when_the_canvas_is_gone_the_watcher_ends_the_browser_and_removes_its_folder() {
        let folder = profile().unwrap();
        let _kept = Folder(folder.clone());
        std::fs::write(folder.join("Cookies"), "kept").unwrap();
        // A stand-in that stays, started on this folder as a browser is, and deaf to a polite request.
        let mut stays = Command::new("sh")
            .args(["-c", "trap '' TERM; while :; do sleep 1; done", "sh"])
            .arg(format!("--user-data-dir={}", folder.display()))
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let (mut watcher, pipe) = watch(&folder).unwrap();
        // The canvas goes without a word: all that happens is that its end of the pipe closes.
        drop(pipe);
        let ended = tokio::time::timeout(Duration::from_secs(20), stays.wait()).await;
        assert!(ended.is_ok(), "the browser outlived the canvas");
        let left = tokio::time::timeout(Duration::from_secs(20), watcher.wait()).await;
        assert!(left.unwrap().unwrap().success());
        assert!(!folder.exists(), "the folder outlived the canvas");
    }

    #[tokio::test]
    async fn the_watcher_touches_no_process_that_was_not_started_on_its_folder() {
        let folder = profile().unwrap();
        let _kept = Folder(folder.clone());
        // One that was started on a folder whose name only begins the same, and one that only names the folder.
        let stranger = |argument: String| {
            Command::new("sh")
                .args(["-c", "while :; do sleep 1; done", "sh"])
                .arg(argument)
                .kill_on_drop(true)
                .spawn()
                .unwrap()
        };
        let mut near = stranger(format!("--user-data-dir={}-other", folder.display()));
        let mut names = stranger(folder.display().to_string());
        let (mut watcher, pipe) = watch(&folder).unwrap();
        drop(pipe);
        let left = tokio::time::timeout(Duration::from_secs(20), watcher.wait()).await;
        assert!(left.unwrap().unwrap().success());
        assert!(!folder.exists());
        assert!(near.try_wait().unwrap().is_none() && names.try_wait().unwrap().is_none(), "a stranger was ended");
        near.kill().await.unwrap();
        names.kill().await.unwrap();
        // And after an end in order the folder is gone already, so it does nothing at all.
        let (mut watcher, pipe) = watch(&folder).unwrap();
        drop(pipe);
        let left = tokio::time::timeout(Duration::from_secs(5), watcher.wait()).await;
        assert!(left.unwrap().unwrap().success());
    }
}
