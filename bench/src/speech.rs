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
    /// The dictation checkout that owns the xAI sign-in, for a dispatcher from before they were one repository.
    pub sign_in: Option<PathBuf>,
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
    let mut command = driver::cli(python, &driver::launcher(root, Some("speak")), home);
    command.current_dir(root);
    command
}

impl Dispatcher {
    fn start(lane: &SpeechLane, root: &Path, authority: &Path, home: PathBuf) -> Result<Self> {
        for dir in ["run", "bin", "state/bnuuy-voice"] {
            driver::private_dir(&home.join(dir))?;
        }
        for tool in ["mpv", "gruve-voices"] {
            fs::copy(std::env::current_exe()?, home.join("bin").join(tool))?;
        }
        fs::write(home.join("state/bnuuy-voice/selection.json"), r#"{"choice": "xai:eve"}"#)?;
        fs::write(home.join("xai-token.json"), r#"{"access_token": "bench-token"}"#)?;
        let (send, events) = channel();
        driver::listen(&home.join("bench.sock"), send)?;

        let path = format!("{}:{}", home.join("bin").display(), std::env::var("PATH")?);
        let sign_in = lane.sign_in.as_ref().map(|dir| format!("{}:", dir.display())).unwrap_or_default();
        let python_path = sign_in + &std::env::var("PYTHONPATH").unwrap_or_default();
        let mut daemon = command(&lane.python, root, &home);
        daemon.arg("daemon").env("PATH", path).env("PYTHONPATH", python_path).env("SSL_CERT_FILE", authority)
            .env("BNUUY_TTS_BIN", home.join("bin/gruve-voices"))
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

    /// Press, first sound, silence between parts, the text that was played.
    fn speak(&self) -> Result<(Instant, Instant, f64, String)> {
        let pressed = Instant::now();
        let mut toggle = command(&self.python, &self.root, &self.home);
        let mut toggle = toggle.arg("toggle").stdin(Stdio::null()).stdout(Stdio::null()).spawn()?;
        let (_, sound) = self.tool("sound")?;
        let (played, _) = self.tool("played ")?;
        if !toggle.wait()?.success() {
            return Err(self.failure("the toggle command failed"));
        }
        let (gaps, text) = played.split_once(' ').ok_or("the player said something else")?;
        Ok((pressed, sound, gaps.parse()?, text.to_owned()))
    }
}

impl Drop for Dispatcher {
    fn drop(&mut self) {
        let _ = Command::new("kill").arg(self.daemon.id().to_string()).status();
        let _ = self.daemon.wait();
    }
}

/// The requests in the order of the text, if they hold all of it once. Only white space between two
/// of them may be missing.
fn in_order<'a>(text: &str, mut requests: Vec<&'a str>) -> Option<Vec<&'a str>> {
    let (mut rest, mut ordered) = (text.trim_start(), Vec::new());
    while !rest.is_empty() {
        let next = requests.iter().position(|r| !r.is_empty() && rest.starts_with(r))?;
        ordered.push(requests.swap_remove(next));
        rest = rest[ordered[ordered.len() - 1].len()..].trim_start();
    }
    requests.is_empty().then_some(ordered)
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
                let (pressed, sound, gaps_ms, played) = dispatcher.speak()?;
                let requests = server.log().requests;
                let spoken: Vec<&str> = requests.iter().filter_map(|r| r.text.as_deref()).collect();
                if in_order(&text, spoken.clone()).is_none_or(|parts| parts.concat() != played) {
                    return Err(dispatcher.failure(&format!("{}: the text was not spoken as it is written", self.scenario)));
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
    fn only_the_whole_text_counts_as_spoken() {
        let text = "One two. Six ten. One two.\n";
        let parts = vec!["Six ten.", "One two.", "One two."];
        assert_eq!(in_order(text, parts), Some(vec!["One two.", "Six ten.", "One two."]));
        assert_eq!(in_order(text, vec!["One two.", "Six ten."]), None);
        assert_eq!(in_order(text, vec!["One two.", "One two.", "One two."]), None);
        assert_eq!(in_order(text, vec!["Onetwo.", "Six ten.", "One two."]), None);
    }

    #[test]
    fn sound_tells_which_text_it_is() {
        let [one, two] = ["One.", "Two."].map(profile::sound);
        assert_eq!(profile::heard(&[&two[..], &one].concat()).as_deref(), Some("Two.One."));
        assert_eq!(profile::heard(&one[..one.len() - 2]), None);
        assert_eq!(profile::heard(&[&one[..100], &two[..], &one[100..]].concat()), None);
    }
}
