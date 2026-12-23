//! Speech: from the key press to the first sound, through the real dispatcher.

use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};
use std::{fs, thread};

use serde::{Deserialize, Serialize};

use crate::driver::{self, Event};
use crate::lane::{Scratch, Variant, ms};
use crate::stand_in::StandIn;
use crate::{Result, clip, link, profile};

const PATIENCE: Duration = Duration::from_secs(20);

#[derive(Serialize, Deserialize)]
pub struct SpeechLane {
    pub scenario: String,
    pub text: PathBuf,
    pub variants: Vec<Variant>,
    /// The speech-to-text engine, which owns the xAI sign-in.
    pub sign_in: PathBuf,
    pub python: PathBuf,
    pub samples: Vec<usize>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct SpeechSample {
    pub scenario: String,
    pub variant: String,
    pub index: usize,
    pub cold: bool,
    pub press_to_sound_ms: f64,
    /// Silence a listener hears because the next part was late.
    pub gaps_ms: f64,
    pub requests: usize,
    /// Characters sent, which is what xAI charges for.
    pub characters: usize,
}

/// One checkout of the dispatcher with a home of its own.
struct Dispatcher {
    daemon: Child,
    root: PathBuf,
    python: PathBuf,
    home: PathBuf,
    events: Receiver<Event>,
}

/// Python looks for the dispatcher in the working directory first.
fn command(python: &Path, root: &Path, home: &Path) -> Command {
    let mut command = driver::cli(python, &root.join("bin/bnuuy-voice"), home);
    command.current_dir(root);
    command
}

impl Dispatcher {
    fn start(lane: &SpeechLane, root: &Path, authority: &Path, home: PathBuf) -> Result<Self> {
        for dir in ["run", "bin", "state/bnuuy-voice"] {
            driver::private_dir(&home.join(dir))?;
        }
        for tool in ["mpv", "bnuuy-tts"] {
            fs::copy(std::env::current_exe()?, home.join("bin").join(tool))?;
        }
        fs::write(home.join("state/bnuuy-voice/selection.json"), r#"{"choice": "xai:eve"}"#)?;
        fs::write(home.join("xai-token.json"), r#"{"access_token": "bench-token"}"#)?;
        let (send, events) = channel();
        driver::listen(&home.join("bench.sock"), send)?;

        let path = format!("{}:{}", home.join("bin").display(), std::env::var("PATH")?);
        let python_path = format!("{}:{}", lane.sign_in.display(), std::env::var("PYTHONPATH").unwrap_or_default());
        let mut daemon = command(&lane.python, root, &home);
        daemon.arg("daemon").env("PATH", path).env("PYTHONPATH", python_path).env("SSL_CERT_FILE", authority)
            .env("BNUUY_TTS_BIN", home.join("bin/bnuuy-tts"))
            .env("BNUUY_VOICE_ACCESS_TOKEN_FILE", home.join("xai-token.json"))
            .env(clip::SOCKET, home.join("bench.sock")).env(clip::CLIP, &lane.text)
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(fs::File::create(home.join("daemon.log"))?);
        let daemon = daemon.spawn().map_err(|e| format!("{}: {e}", lane.python.display()))?;
        let dispatcher = Self { daemon, root: root.into(), python: lane.python.clone(), home, events };
        let socket = dispatcher.home.join("run/bnuuy-voice/control.sock");
        let deadline = Instant::now() + PATIENCE;
        while UnixStream::connect(&socket).is_err() {
            if Instant::now() > deadline {
                return Err(dispatcher.failure("the dispatcher did not start"));
            }
            thread::sleep(Duration::from_millis(20));
        }
        Ok(dispatcher)
    }

    fn failure(&self, what: &str) -> crate::Error {
        let log = fs::read_to_string(self.home.join("daemon.log")).unwrap_or_default();
        // The dispatcher clears its worker's log away and keeps what it said.
        let status = command(&self.python, &self.root, &self.home).arg("status").output();
        let log = log + &status.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
        format!("{what}\n{log}").into()
    }

    fn tool(&self, name: &str) -> Result<(String, Instant)> {
        match self.events.recv_timeout(PATIENCE) {
            Ok(Event::Tool(message, at)) if message.starts_with(name) => Ok((message[name.len()..].to_owned(), at)),
            Ok(Event::Tool(message, _)) => Err(self.failure(&format!("expected {name}, got {message}"))),
            _ => Err(self.failure(&format!("gave up waiting for {name}"))),
        }
    }

    /// Press, first sound, bytes played, silence between parts.
    fn speak(&self) -> Result<(Instant, Instant, usize, f64)> {
        let pressed = Instant::now();
        let mut toggle = command(&self.python, &self.root, &self.home);
        let mut toggle = toggle.arg("toggle").stdin(Stdio::null()).stdout(Stdio::null()).spawn()?;
        let (_, sound) = self.tool("sound")?;
        let (played, _) = self.tool("played ")?;
        if !toggle.wait()?.success() {
            return Err(self.failure("the toggle command failed"));
        }
        let (bytes, gaps) = played.split_once(' ').ok_or("the player said something else")?;
        Ok((pressed, sound, bytes.parse()?, gaps.parse()?))
    }
}

impl Drop for Dispatcher {
    fn drop(&mut self) {
        let _ = Command::new("kill").arg(self.daemon.id().to_string()).status();
        let _ = self.daemon.wait();
    }
}

/// Whether the requests hold the text once, all of it. They may arrive in any order, and lose the
/// spaces between them.
fn complete(text: &str, requests: &[&str]) -> bool {
    let squeeze = |text: &str| text.split_whitespace().collect::<String>();
    let whole = squeeze(text);
    let mut parts: Vec<_> = requests.iter().map(|r| squeeze(r)).collect();
    parts.sort_by_key(|part| whole.find(part.as_str()));
    parts.concat() == whole
}

impl SpeechLane {
    pub fn run(&self) -> Result<Vec<SpeechSample>> {
        let profile = profile::profile("xai");
        let scratch = Scratch::new()?;
        link::shape(profile.host, profile.rtt_ms, profile::UPLINK_MBIT, &scratch.0)?;
        let authority = scratch.0.join("authority.pem");
        let server = StandIn::start(profile, &authority)?;
        let text = fs::read_to_string(&self.text)?;

        let mut dispatchers = Vec::new();
        for (n, variant) in self.variants.iter().enumerate() {
            dispatchers.push((variant, Dispatcher::start(self, &variant.root, &authority, scratch.0.join(n.to_string()))?));
        }
        let mut samples = Vec::new();
        for (turn, &index) in self.samples.iter().enumerate() {
            let mut order: Vec<_> = dispatchers.iter().collect();
            if index % 2 == 1 {
                order.reverse();
            }
            for (variant, dispatcher) in order {
                server.begin(0.0);
                let (pressed, sound, played, gaps_ms) = dispatcher.speak()?;
                let requests = server.log().requests;
                let spoken: Vec<&str> = requests.iter().filter_map(|r| r.text.as_deref()).collect();
                let sent: usize = spoken.iter().map(|t| profile::sound_bytes(t)).sum();
                if !complete(&text, &spoken) || played != sent {
                    return Err(dispatcher.failure(&format!("{}: part of the text was not spoken", self.scenario)));
                }
                samples.push(SpeechSample {
                    scenario: self.scenario.clone(), variant: variant.name.clone(), index, cold: turn == 0,
                    press_to_sound_ms: ms(pressed, sound), gaps_ms, requests: requests.len(),
                    characters: spoken.iter().map(|t| t.chars().count()).sum(),
                });
                // The dispatcher notices the end of its worker a little later.
                thread::sleep(Duration::from_millis(500));
                server.hang_up();
            }
        }
        Ok(samples)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repeated_word_does_not_make_up_for_a_missing_one() {
        let text = "One two. Six ten.\n";
        assert!(complete(text, &["Six ten.", "One two."]));
        assert!(!complete(text, &["One two."]));
        assert!(!complete(text, &["One two.", "One two."]));
    }
}
