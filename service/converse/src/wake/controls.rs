//! Local routing. The dictation phrase stands alone, never inside an order.
//! A profile with explicit assistant names replaces the example names.
use anyhow::{Context, ensure};
use gruve_events::{Cue, Phrase, SegId};
use gruve_steps::WindowAtStart;
use serde::Deserialize;
use std::path::Path;

use super::{HandsFree, words};
use crate::dictation::Start;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Controls {
    pub assistant: Vec<String>,
    pub dictate: Option<String>,
    /// Only populated when an independent Live backend owns this wake.
    #[serde(skip)]
    pub live: Option<String>,
    pub submit: bool,
    pub contextual_replies: bool,
    pub hush_key: bool,
    /// While PC audio is active require a named wake on the listener's
    /// verified Voice Portal input. Never enable unattended follow-ups.
    pub phone_during_playback: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Document {
    hands_free: Controls,
}

impl Controls {
    pub fn read(path: &Path) -> anyhow::Result<Self> {
        let content = match std::fs::read_to_string(path) {
            Ok(content) => content,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => return Err(error.into()),
        };
        let Document { mut hands_free } =
            toml::from_str(&content).with_context(|| format!("reading {}", path.display()))?;
        ensure!(
            hands_free.assistant.len() <= 12,
            "Too many assistant phrases"
        );
        ensure!(
            !hands_free.phone_during_playback || !hands_free.assistant.is_empty(),
            "Choose explicit assistant names before enabling the phone during playback."
        );
        for name in hands_free
            .assistant
            .iter_mut()
            .chain(hands_free.dictate.iter_mut())
        {
            *name = words::plain(name);
            ensure!(
                !name.is_empty() && name.len() <= 96,
                "Choose a short, distinct wake phrase."
            );
        }
        if let Some(name) = &hands_free.dictate {
            ensure!(
                name.split_whitespace().count() >= 2,
                "Use at least two words to start dictation."
            );
            ensure!(
                hands_free.address(name, false).is_none()
                    && !hands_free
                        .assistant
                        .iter()
                        .any(|other| other.starts_with(&format!("{name} "))),
                "Dictation and assistant addresses must be distinct."
            );
        }
        // A longer name cannot be shadowed by a shorter prefix.
        hands_free
            .assistant
            .sort_by_key(|s| std::cmp::Reverse(s.split_whitespace().count()));
        Ok(hands_free)
    }

    pub(super) fn address<'a>(&self, text: &'a str, replying: bool) -> Option<(Phrase, &'a str)> {
        if self.assistant.is_empty() {
            return words::final_address(text, replying);
        }
        let plain = words::plain(text);
        for name in self.spellings() {
            if let Some(suffix) = plain.strip_prefix(name)
                && (suffix.is_empty() || suffix.starts_with(' '))
            {
                let tail = words::after(text, name.split_whitespace().count());
                if tail.starts_with(['\'', '’']) || suffix.starts_with(" s ") {
                    return None;
                }
                return Some((Phrase::Configured, tail));
            }
        }
        None
    }

    /// Parakeet transcribes the same spoken address as one or two words.
    /// Do not accept either bare "Groove" or a generic greeting.
    pub(super) fn spellings(&self) -> impl Iterator<Item = &str> {
        self.assistant.iter().flat_map(|name| {
            let alternatives: &[&str] = match name.as_str() {
                "hey groove" => &["haygroove", "heygroove", "hay groove", "hey gruve"],
                "hey groovy" => &["haygroovy", "heygroovy", "hay groovy"],
                _ => &[],
            };
            std::iter::once(name.as_str()).chain(alternatives.iter().copied())
        })
    }

    pub(super) fn starts_dictation(&self, text: &str) -> bool {
        self.dictate
            .as_ref()
            .is_some_and(|phrase| words::plain(text) == *phrase)
    }

    pub(crate) fn enable_live(&mut self, name: &str) -> anyhow::Result<()> {
        let name = words::plain(name);
        ensure!(
            !name.is_empty() && name.len() <= 96,
            "Choose a short Live wake phrase."
        );
        for phrase in Self::live_spellings(&name) {
            ensure!(
                !self.starts_dictation(phrase)
                    && self.address(phrase, false).is_none()
                    && !self
                        .spellings()
                        .any(|other| other.starts_with(&format!("{phrase} "))),
                "Use a distinct wake phrase for Live."
            );
        }
        self.live = Some(name);
        Ok(())
    }

    fn live_spellings(name: &str) -> impl Iterator<Item = &str> {
        std::iter::once(name).chain((name == "epsilon zero").then_some("epsilon 0"))
    }

    pub(super) fn starts_live(&self, text: &str) -> bool {
        self.live.as_ref().is_some_and(|name| {
            let heard = words::plain(text);
            !text.contains(['"', '“', '”']) && Self::live_spellings(name).any(|p| heard == p)
        })
    }

    pub(crate) fn label(&self) -> String {
        let mut label = if self.assistant.is_empty() {
            "Say “Number One” or “Computer” for the assistant.".to_owned()
        } else {
            format!("Say “{}” for the assistant.", self.assistant.join("” or “"))
        };
        if let Some(name) = &self.dictate {
            label.push_str(&format!(" Say “{name}” and wait for the dictation cue."));
        }
        if let Some(name) = &self.live {
            label.push_str(&format!(" Say “{name}” for GPT Live."));
        }
        label
    }
}

impl HandsFree {
    pub(super) fn start_dictation(&mut self, seg: SegId, target: Option<WindowAtStart>, now: u64) {
        let Some(aim) = target.as_ref().and_then(WindowAtStart::aim) else {
            self.notice = Some("Cannot confirm the focused window. Dictation did not start.");
            self.feedback = Some(Cue::ErrorAction);
            return;
        };
        self.cancel();
        self.clear_gap();
        let id = format!("{}-{now}-{}", std::process::id(), seg.0);
        self.reading.expected = self.controls.submit.then(|| (id.clone(), self.phone));
        self.start = Some(Start {
            id,
            window: aim.window,
            submit: self.controls.submit,
            judge: self.controls.contextual_replies,
        });
        self.starting = true;
        self.notice = Some("Starting dictation. Wait for the recording cue.");
    }

    pub fn start_result(&mut self, ok: bool) {
        if !self.starting {
            return;
        }
        self.starting = false;
        if !ok && !self.dictating {
            self.reading.expected = None;
            self.feedback = Some(Cue::ErrorEngine);
            self.notice =
                Some("Dictation could not start. Check Segmented recognition and window focus.");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> anyhow::Result<Controls> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("controls.toml");
        std::fs::write(&file, format!("[hands_free]\n{text}"))?;
        Controls::read(&file)
    }

    #[test]
    fn configured_addresses_are_distinct_and_replace_legacy_names() {
        let c = read("assistant=['Hey Groove', 'Hey Groovy']\ndictate='Command Home'\nsubmit=true")
            .unwrap();
        for a in [
            "Hey, Groove! Q Read A.py",
            "hey groovy: Q Read A.py",
            "Haygroove Q. Read A.py",
        ] {
            let (_, order) = c.address(a, false).unwrap();
            assert_eq!(words::route(order), Some(("queue", "Read A.py")));
        }
        for a in [
            "Computer, help",
            "Number one, please",
            "Hey, Grooves",
            "Hey Groove’s status",
            "Say Hey Groove",
            "Command Home",
        ] {
            assert!(c.address(a, false).is_none());
        }
        assert!(c.starts_dictation("Command-Home."));
        assert!(!c.starts_dictation("the key combination is Command Home."));
        assert!(!c.starts_dictation("Command home made it work."));
        assert!(read("assistant=['A B']\ndictate='a b c'").is_err());
        assert!(read("dictate='start'").is_err());
    }
}
