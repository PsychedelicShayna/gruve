//! Runs dictations through the real controller and engine, the way a key binding does.

use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, symlink};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use crate::profile::Profile;
use crate::{Result, clip};

const PATIENCE: Duration = Duration::from_secs(60);
/// "bench-key" in the double Base64 the engines store keys in.
const KEY: &str = "WW1WdVkyZ3RhMlY1";

pub enum Event {
    /// From the microphone or keyboard stand-in.
    Tool(String, Instant),
    /// The `state` the controller published.
    State(String, Instant),
}

/// One checkout of the speech-to-text engine with a home of its own.
pub struct Controller {
    daemon: Child,
    command: Vec<OsString>,
    python: PathBuf,
    home: PathBuf,
    events: Receiver<Event>,
}

pub struct Setup<'a> {
    pub root: &'a Path,
    pub python: &'a Path,
    pub silero: &'a Path,
    pub clip: &'a Path,
    pub authority: &'a Path,
    pub home: PathBuf,
}

pub struct Dictation {
    pub start_pressed: Instant,
    pub mic_open: Instant,
    pub stop_pressed: Instant,
    pub mic_closed: Instant,
    pub delivered: Instant,
    pub text: String,
}

pub fn private_dir(path: &Path) -> Result<()> {
    fs::DirBuilder::new().recursive(true).mode(0o700).create(path)?;
    Ok(())
}

pub fn listen(socket: &Path, events: Sender<Event>) -> Result<()> {
    let listener = UnixListener::bind(socket)?;
    thread::spawn(move || {
        for mut client in listener.incoming().flatten() {
            let mut message = String::new();
            let read = client.read_to_string(&mut message);
            if read.is_err() || events.send(Event::Tool(message, Instant::now())).is_err() {
                return;
            }
        }
    });
    Ok(())
}

/// How a checkout starts one part of the voice stack: `None` is dictation, `"speak"` the choice of voice.
/// Before they were one repository, each was a program of its own.
pub fn launcher(root: &Path, part: Option<&str>) -> Vec<OsString> {
    let gruve = root.join("service/bin/gruve");
    if gruve.exists() {
        return std::iter::once(gruve.into()).chain(part.map(Into::into)).collect();
    }
    vec![root.join(if part.is_some() { "bin/bnuuy-voice" } else { "bin/bnuuy-stt" }).into()]
}

/// A command of the voice stack that lives in `home` instead of the user's directories.
pub fn cli(python: &Path, command: &[OsString], home: &Path) -> Command {
    let mut cli = Command::new(python);
    cli.args(command).env("HOME", home).env("XDG_RUNTIME_DIR", home.join("run"));
    for (name, dir) in [("CONFIG", "config"), ("STATE", "state"), ("DATA", "data"), ("CACHE", "cache")] {
        cli.env(format!("XDG_{name}_HOME"), home.join(dir));
    }
    cli
}

impl Controller {
    pub fn start(setup: &Setup, profile: &Profile) -> Result<Self> {
        let home = &setup.home;
        let tools = home.join("bin");
        let config = home.join("config/bnuuy-stt");
        for dir in ["run", "bin", "data/bnuuy-stt", "state/bnuuy-stt", "config/bnuuy-stt/keys",
                    "config/bnuuy-stt/presets", "config/bnuuy-stt/input-methods"] {
            private_dir(&home.join(dir))?;
        }
        // Copies, not links: the controller resolves links, and these programs go by their name.
        let myself = std::env::current_exe()?;
        fs::copy(&myself, tools.join("pw-record"))?;
        fs::copy(&myself, config.join("input-methods/bench-keyboard"))?;
        symlink("input-methods/bench-keyboard", config.join("active-input-method"))?;
        symlink(setup.silero, home.join("data/bnuuy-stt/silero-v6.2.onnx"))?;
        fs::write(home.join("state/bnuuy-stt/selection.json"), format!(r#"{{"engine": "{}"}}"#, profile.engine))?;
        fs::write(home.join("xai-token.json"), r#"{"access_token": "bench-token"}"#)?;
        let mut key = fs::OpenOptions::new().write(true).create_new(true).mode(0o600)
            .open(config.join(format!("keys/{}.b64", profile.provider)))?;
        key.write_all(KEY.as_bytes())?;

        let (send, events) = channel();
        let socket = home.join("bench.sock");
        listen(&socket, send.clone())?;

        let command = launcher(setup.root, None);
        let path = format!("{}:{}", tools.display(), std::env::var("PATH")?);
        let mut daemon = cli(setup.python, &command, home);
        // Python looks for the engine in the working directory first.
        daemon.arg("daemon").current_dir(setup.root).env("PATH", path).env("SSL_CERT_FILE", setup.authority)
            .env("BNUUY_VOICE_ACCESS_TOKEN_FILE", home.join("xai-token.json"))
            .env(clip::SOCKET, &socket).env(clip::CLIP, setup.clip)
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(fs::File::create(home.join("daemon.log"))?);
        let daemon = daemon.spawn().map_err(|e| format!("{}: {e}", setup.python.display()))?;
        let controller = Self { daemon, command, python: setup.python.into(), home: home.clone(), events };
        controller.subscribe(send)?;
        controller.state("idle")?;
        Ok(controller)
    }

    fn subscribe(&self, events: Sender<Event>) -> Result<()> {
        let path = self.home.join("run/bnuuy-stt/control.sock");
        let deadline = Instant::now() + PATIENCE;
        let mut socket = loop {
            match UnixStream::connect(&path) {
                Ok(socket) => break socket,
                Err(_) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
                Err(e) => return Err(self.failure(&format!("controller did not start: {e}"))),
            }
        };
        socket.write_all(b"{\"command\":\"subscribe\"}\n")?;
        thread::spawn(move || {
            for line in BufReader::new(socket).lines().map_while(std::io::Result::ok) {
                let now = Instant::now();
                let state = serde_json::from_str::<serde_json::Value>(&line).ok()
                    .and_then(|v| Some(v.get("state")?.as_str()?.to_owned()));
                if state.is_none_or(|s| events.send(Event::State(s, now)).is_err()) {
                    return;
                }
            }
        });
        Ok(())
    }

    fn failure(&self, what: &str) -> crate::Error {
        let log = fs::read_to_string(self.home.join("daemon.log")).unwrap_or_default();
        format!("{what}\n{log}").into()
    }

    fn wait<T>(&self, what: &str, mut want: impl FnMut(Event) -> Option<T>) -> Result<T> {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.events.recv_timeout(left) {
                Ok(Event::State(state, _)) if state == "error" => return Err(self.failure("the controller reported an error")),
                Ok(event) => if let Some(found) = want(event) { return Ok(found) },
                Err(_) => return Err(self.failure(&format!("gave up waiting for {what}"))),
            }
        }
    }

    fn state(&self, name: &str) -> Result<Instant> {
        self.wait(name, |e| match e { Event::State(s, at) if s == name => Some(at), _ => None })
    }

    fn tool(&self, name: &str) -> Result<(String, Instant)> {
        self.wait(name, |e| match e { Event::Tool(m, at) => Some((m.strip_prefix(name)?.to_owned(), at)), _ => None })
    }

    fn press(&self) -> Result<(Instant, Child)> {
        let pressed = Instant::now();
        let child = cli(&self.python, &self.command, &self.home).arg("toggle")
            .stdin(Stdio::null()).stdout(Stdio::null()).spawn()?;
        Ok((pressed, child))
    }

    pub fn dictate(&self) -> Result<Dictation> {
        let (start_pressed, mut start) = self.press()?;
        let (_, mic_open) = self.tool("mic-open")?;
        self.tool("mic-done")?;
        let (stop_pressed, mut stop) = self.press()?;
        let mic_closed = self.state("transcribing")?;
        let (text, delivered) = self.tool("text ")?;
        self.state("idle")?;
        for child in [&mut start, &mut stop] {
            if !child.wait()?.success() {
                return Err(self.failure("the toggle command failed"));
            }
        }
        Ok(Dictation { start_pressed, mic_open, stop_pressed, mic_closed, delivered, text })
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        // The daemon ends its engine on SIGTERM; killing it outright would leave the engine behind.
        end(&mut self.daemon);
    }
}

/// Asks our own child to end and waits for it. Until then its number cannot mean another process.
pub fn end(child: &mut Child) {
    let pid = child.id();
    assert!(pid > 1); // `kill` would take 0 or 1 for many processes.
    let _ = Command::new("kill").arg(pid.to_string()).status();
    let _ = child.wait();
}
