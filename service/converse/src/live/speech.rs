//! Silences what the Live frontend says, and nothing else.
//!
//! NeoPi plays the speech itself and has no command to silence it. So this mutes NeoPi's own
//! playback stream on the sound server. The microphone, the call and the handoffs go on.
//! If NeoPi gets such a command, only [`Speech::apply`] has to change.
//!
//! WirePlumber remembers the mute of a stream under the name of its application, which every
//! NeoPi shares. That is why a call is unmuted again before it closes, and why each call begins
//! by unmuting. Two properties in NeoPi's environment could keep its mute apart, but not without
//! harm. With `state.restore-props=false`, WirePlumber 0.5.15 lets the stream start at volume
//! zero. Another application name loses the volume and the microphone that the person has chosen.
//! Every program that NeoPi starts would inherit both.

use std::ffi::OsString;
use std::process::Stdio;
use std::time::Duration;

use serde_json::Value;
use tokio::process::Command;
use tokio::time::{Instant, timeout};

/// What NeoPi calls its streams.
const STREAM: &str = "voice";
/// NeoPi can open its stream again during a call. The new one has to be silent as well.
const LOOK_AGAIN: Duration = Duration::from_secs(1);
/// Must stay below the limit of a step in `drive`, which would end the call.
const LIMIT: Duration = Duration::from_secs(2);
/// How often a stream is looked for that should be audible.
const TRIES: u8 = 15;

const MISSING: &str = "Epsilon's speech has no playback stream right now. Nothing was changed.";
const UNCONFIRMED: &str = "The sound server did not confirm the change of Epsilon's speech.";

pub(super) struct Speech {
    pactl: Vec<OsString>,
    /// Without one there is nothing to look for.
    process: Option<u32>,
    wanted: bool,
    /// As last read back.
    muted: bool,
    tries: u8,
    pub(super) look: Option<Instant>,
}

impl Speech {
    pub(super) fn of(process: Option<u32>) -> Self {
        Self::through(vec!["pactl".into()], process)
    }

    pub(super) fn through(pactl: Vec<OsString>, process: Option<u32>) -> Self {
        Self {
            pactl,
            process,
            wanted: false,
            muted: false,
            tries: 0,
            look: None,
        }
    }

    /// A call has connected. An earlier one may have left a mute behind.
    pub(super) fn begin(&mut self) {
        self.muted = false;
        self.want_sound();
    }

    fn want_sound(&mut self) {
        self.wanted = false;
        self.tries = TRIES;
        self.look = self.process.map(|_| Instant::now());
    }

    /// If it fails, speech is meant to be audible, whatever was asked for.
    pub(super) async fn set(&mut self, muted: bool) -> Result<(), &'static str> {
        if let Err(why) = self.apply(muted).await {
            self.want_sound();
            return Err(why);
        }
        self.wanted = muted;
        self.settled();
        Ok(())
    }

    fn settled(&mut self) {
        self.muted = self.wanted;
        self.look = self.wanted.then(|| Instant::now() + LOOK_AGAIN);
    }

    /// Whether speech is muted, if that has just changed.
    pub(super) async fn check(&mut self) -> Option<bool> {
        let before = self.muted;
        if self.apply(self.wanted).await.is_ok() {
            self.settled();
        } else {
            self.tries = self.tries.saturating_sub(1);
            let again = self.wanted || self.tries > 0;
            self.look = again.then(|| Instant::now() + LOOK_AGAIN);
        }
        (self.muted != before).then_some(self.muted)
    }

    /// The call is over. Its stream has to be audible once more while it still exists.
    pub(super) async fn release(&mut self) {
        // An unfinished look can also mean that a change was never confirmed.
        if (self.muted || self.look.is_some())
            && let Err(why) = self.apply(false).await
        {
            crate::complain::complain("unmuting Live speech after a call", why);
        }
        self.wanted = false;
        self.muted = false;
        self.look = None;
    }

    async fn apply(&self, muted: bool) -> Result<(), &'static str> {
        let process = self.process.ok_or(MISSING)?;
        let change = async {
            let streams = self.streams(process).await?;
            if streams.is_empty() {
                return Err(MISSING);
            }
            if streams.iter().all(|(_, now)| *now == muted) {
                return Ok(());
            }
            for (index, _) in streams {
                let state = if muted { "1" } else { "0" };
                self.ask(&["set-sink-input-mute", &index.to_string(), state])
                    .await?;
            }
            let streams = self.streams(process).await?;
            match !streams.is_empty() && streams.iter().all(|(_, now)| *now == muted) {
                true => Ok(()),
                false => Err(UNCONFIRMED),
            }
        };
        timeout(LIMIT, change).await.unwrap_or(Err(UNCONFIRMED))
    }

    /// The number of each stream that this process speaks through, and whether it is muted.
    async fn streams(&self, process: u32) -> Result<Vec<(u64, bool)>, &'static str> {
        let list = self.ask(&["-f", "json", "list", "sink-inputs"]).await?;
        let list: Vec<Value> = serde_json::from_str(&list).map_err(|_| UNCONFIRMED)?;
        let process = process.to_string();
        list.iter()
            .filter(|stream| {
                let about = &stream["properties"];
                about["application.process.id"] == process.as_str() && about["media.name"] == STREAM
            })
            .map(|stream| Some((stream["index"].as_u64()?, stream["mute"].as_bool()?)))
            .collect::<Option<_>>()
            .ok_or(UNCONFIRMED)
    }

    async fn ask(&self, words: &[&str]) -> Result<String, &'static str> {
        let output = Command::new(&self.pactl[0])
            .args(&self.pactl[1..])
            .args(words)
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .output()
            .await
            .map_err(|_| "Cannot run pactl to change Epsilon's speech.")?;
        if !output.status.success() {
            return Err(UNCONFIRMED);
        }
        // Another program's title may be any bytes.
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}
