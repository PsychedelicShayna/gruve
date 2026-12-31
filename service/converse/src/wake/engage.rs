//! Conversation turns after the initial wake. No ambient transcript is
//! journalled or handed to NeoPi before admission. The context cache is
//! separate from the user's persistent NeoPi conversation.
use std::collections::VecDeque;
use std::path::Path;
use std::time::Duration;

use gruve_events::{Began, Cue, Event, Window};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{HandsFree, LONG_MS, Moment, Reply, words};

const REMEMBER_MS: u64 = 60 * 60 * 1000;
const NUDGE_MS: u64 = 18_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Verdict {
    Accept,
    Ignore,
    Hold,
    Confirm,
    #[default]
    Unavailable,
}

pub(crate) struct Inquiry {
    pub revision: u64,
    body: Value,
}

impl Inquiry {
    #[cfg(test)]
    pub(super) fn evidence(&self) -> String {
        self.body.to_string()
    }

    pub async fn ask(&self, socket: &Path) -> Verdict {
        let reply = tokio::time::timeout(
            Duration::from_secs(3),
            crate::dictation::exchange(socket, self.body.clone()),
        )
        .await;
        match reply {
            Ok(Ok(data)) => serde_json::from_value(data["verdict"].clone()).unwrap_or_default(),
            _ => Verdict::Unavailable,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Check {
    #[default]
    Clear,
    Needed,
    InFlight,
    Hold,
    Confirm,
}

#[derive(Default)]
pub(super) struct Context {
    history: VecDeque<(u64, &'static str, String)>,
    revision: u64,
    check: Check,
    nudge: bool,
}

impl Context {
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.history.len()
    }

    pub(super) fn forget_pending(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.check = Check::Clear;
        self.nudge = false;
    }

    pub(super) fn clear(&mut self) {
        self.forget_pending();
        self.history.clear();
    }

    pub(super) fn expire(&mut self, now: u64) {
        while self
            .history
            .front()
            .is_some_and(|(at, _, _)| now.saturating_sub(*at) >= REMEMBER_MS)
        {
            self.history.pop_front();
        }
    }

    pub(super) fn waiting(&self) -> bool {
        self.check != Check::Clear
    }

    pub(super) fn scoring(&self) -> bool {
        matches!(self.check, Check::Needed | Check::InFlight)
    }

    pub(super) fn need(&mut self) {
        self.forget_pending();
        self.check = Check::Needed;
    }
}

fn excerpt(text: &str, max_chars: usize) -> &str {
    let first = text
        .char_indices()
        .rev()
        .nth(max_chars - 1)
        .map_or(0, |(i, _)| i);
    &text[first..]
}

pub(super) fn wants_time(words: &str) -> bool {
    let mut rest = words;
    for _ in 0..4 {
        match rest.split_once(' ') {
            Some(("okay" | "ok" | "well" | "then" | "so" | "please" | "yeah", tail)) => rest = tail,
            _ => break,
        }
    }
    matches!(
        rest,
        "wait"
            | "hold on"
            | "wait a second"
            | "one second"
            | "one moment"
            | "wait i have more"
            | "wait i have more for you"
            | "i have more"
            | "i have more for you"
            | "i have more to say"
            | "give me a second"
            | "give me a moment"
            | "keep listening"
            | "i m still talking"
            | "in that case"
            | "in that case then"
    )
}

impl HandsFree {
    pub(crate) fn remember(&mut self, who: &'static str, text: &str, now: u64) {
        if !self.controls.contextual_replies || text.trim().is_empty() {
            return;
        }
        self.context.expire(now);
        if self.context.history.len() == 6 {
            self.context.history.pop_front();
        }
        self.context
            .history
            .push_back((now, who, excerpt(text, 480).to_owned()));
    }

    /// Clear the local inference buffer even when starting the remote session
    /// takes time. Rejected room speech never replaces a conversation turn.
    pub(super) fn note_context(&mut self, event: &Event, at: Moment) {
        match event {
            Event::NewSessionWanted => {
                self.cancel();
                self.context.clear();
            }
            Event::Addressed { text, .. } | Event::Typed { text } => {
                self.remember("speaker", text, at.mono_ms);
                if self.controls.contextual_replies
                    && !self.dictating
                    && !self.paused()
                    && self.playing == Some(false)
                {
                    self.reply = Some(Reply::new(Window::Short, at.mono_ms));
                }
            }
            _ => {}
        }
    }

    pub(crate) fn inquiry(&mut self, now: u64) -> Option<Inquiry> {
        if self.context.check != Check::Needed
            || self.blocked(now)
            || self.pieces.values().any(|p| !p.blocked)
        {
            return None;
        }
        let order = self.pending.as_ref()?;
        self.context.expire(now);
        let history: Vec<_> = self
            .context
            .history
            .iter()
            .map(|(_, role, text)| (role, text))
            .collect();
        let tail = excerpt(&order.text, 1500);
        let text = if self.context.nudge {
            format!("{tail}\n[The speaker called the assistant again immediately after this.]")
        } else {
            tail.to_owned()
        };
        self.context.check = Check::InFlight;
        Some(Inquiry {
            revision: self.context.revision,
            body: json!({"command":"voice-judge", "text":text, "history":history,
                         "expected":order.began == Began::Window(Window::Long)}),
        })
    }

    pub(crate) fn decide(&mut self, revision: u64, mut verdict: Verdict, now: u64) {
        if self.context.revision != revision || self.context.check != Check::InFlight {
            return;
        }
        // Never commit an old decision underneath the next onset, even if
        // that speech turns out to add nothing.
        if self.pieces.values().any(|p| !p.blocked) {
            self.context.need();
            return;
        }
        let Some(order) = self.pending.as_mut() else {
            self.context.forget_pending();
            return;
        };
        if verdict == Verdict::Unavailable && words::follow_up(&words::plain(&order.text)) {
            verdict = Verdict::Accept;
        }
        match verdict {
            Verdict::Accept => {
                self.context.forget_pending();
                self.cue = true;
            }
            Verdict::Ignore => {
                // Retain the old conversation. Don't send a room fragment,
                // and don't turn it into part of the next request either.
                self.pending = None;
                self.context.forget_pending();
                self.reply = Some(Reply::new(Window::Short, now));
                self.notice = Some("Left that out. Still listening for your reply.");
            }
            Verdict::Hold => {
                self.context.check = Check::Hold;
                order.due = now + NUDGE_MS;
                self.notice = Some("Go ahead. Listening for the rest.");
            }
            Verdict::Confirm | Verdict::Unavailable => {
                self.context.check = Check::Confirm;
                order.due = now + NUDGE_MS;
                self.notice = Some(if verdict == Verdict::Unavailable {
                    "Could not check that reply. Use your wake name and say “that was for you”."
                } else {
                    "Did you mean me? Use your wake name and say “that was for you”."
                });
                self.feedback = Some(Cue::Attention);
            }
        }
    }

    /// A weak first fragment can be understood after a repeated address. A
    /// consequential action held for confirmation needs an explicit answer.
    pub(super) fn nudge(&mut self, words: &str, now: u64) -> bool {
        let Some(pending) = self.pending.as_mut() else {
            return false;
        };
        if self.context.waiting()
            && matches!(
                words,
                "that was for you" | "i meant you" | "yes that was for you"
            )
        {
            self.context.forget_pending();
            pending.due = now;
            self.cue = true;
            return true;
        }
        if self.context.check == Check::Hold && words.is_empty() {
            self.context.need();
            self.context.nudge = true;
            pending.due = now;
            return true;
        }
        false
    }

    pub(super) fn extend(&mut self, now: u64) {
        if let Some(order) = self.pending.as_mut() {
            self.context.forget_pending();
            self.context.check = Check::Hold;
            order.due = now + LONG_MS;
        } else {
            self.reply = Some(Reply::new(Window::Long, now));
        }
        self.notice = Some("Take your time. Listening without a wake name.");
        self.cue = true;
    }

    pub(super) fn check_expiry(&mut self, now: u64) -> bool {
        if !self.context.waiting() {
            return false;
        }
        if !self.context.scoring() && self.pending.as_ref().is_none_or(|order| order.due <= now) {
            self.context.forget_pending();
            self.pending = None;
            self.reply = None;
            self.notice = Some("No further words. Nothing sent.");
            self.feedback = Some(Cue::Closed);
        }
        true
    }

    /// “Hey Groove, interrupt” is a single explicit wake. Keep its slot for
    /// the rest of that order, even if the person pauses to think.
    pub(super) fn spoken_floor(&mut self, piece: &super::Piece, now: u64) {
        if piece.phone.is_none() {
            self.give_floor(now);
            return;
        }
        self.cancel();
        self.clear_gap();
        self.pending_phone = piece.phone;
        self.pending = Some(super::Order {
            began: Began::Wake(gruve_events::Phrase::Configured),
            from: piece.from,
            target: piece.target.clone(),
            image: None,
            text: String::new(),
            parts: Vec::new(),
            changed: false,
            due: now + LONG_MS,
        });
        self.cue = true;
        self.notice = Some("Listening for the rest of your order.");
    }

    pub(crate) fn give_floor(&mut self, now: u64) {
        self.cancel();
        self.clear_gap();
        if self.phone_playback().is_some() {
            self.notice = Some("Silenced. Use a wake phrase during playback.");
            return;
        }
        if !self.listener_ready() || self.dictating || self.playing != Some(false) {
            self.notice = Some("Voice silenced. The microphone is unavailable.");
            return;
        }
        self.quiet_after = now;
        self.reply = Some(Reply::new(Window::Long, now));
        self.after_voice = self.speaking.then_some(Window::Long);
        self.notice = Some("Listening. Take your time.");
        self.cue = true;
    }
}
