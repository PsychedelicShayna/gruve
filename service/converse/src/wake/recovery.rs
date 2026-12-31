//! A wake cue promises feedback, even if no publishable utterance ever exists.
//! Only confirmed words from before a gap can be held, and only in memory.

use gruve_events::{Began, Command, Cue};

use super::{HandsFree, Order, sequence, words};

const KEEP_MS: u64 = 120_000;
const REMEMBER_MS: u64 = 600_000;

pub(super) struct Gap {
    at: u64,
    draft: Option<Order>,
}

impl HandsFree {
    pub(super) fn clear_gap(&mut self) {
        self.gap = None;
        self.feedback = None;
    }

    pub(super) fn interrupted(&mut self, now: u64, why: &'static str) {
        let draft = self
            .pending
            .take()
            .filter(|o| {
                matches!(o.began, Began::Wake(_)) && !o.text.is_empty() && o.text != "Stop."
            })
            .map(|mut order| {
                order.image = None;
                order
            });
        self.cancel();
        self.feedback = Some(if draft.is_some() {
            Cue::Kept
        } else {
            Cue::ErrorTranscribe
        });
        self.notice = Some(why);
        self.gap = Some(Gap { at: now, draft });
    }

    pub(super) fn expire_gap(&mut self, now: u64) {
        if let Some(gap) = &mut self.gap {
            if now >= gap.at + KEEP_MS && gap.draft.take().is_some() && self.pending.is_none() {
                self.notice = Some("Unsent draft expired. Nothing was sent.");
                self.feedback = Some(Cue::Closed);
            }
            if now >= gap.at + REMEMBER_MS {
                self.gap = None;
            }
        }
    }

    pub fn take_feedback(&mut self) -> Option<Cue> {
        self.feedback.take()
    }

    pub(super) fn has_draft(&self) -> bool {
        self.gap.as_ref().is_some_and(|gap| gap.draft.is_some())
    }

    pub fn take_gap_for_prompt(&mut self, now: u64) -> bool {
        self.gap
            .take()
            .is_some_and(|gap| now < gap.at + REMEMBER_MS)
    }

    pub(super) fn draft_control(&mut self, text: &str, now: u64) -> bool {
        let command = text.strip_prefix("please ").unwrap_or(text);
        if matches!(
            command,
            "discard draft" | "discard the draft" | "cancel draft"
        ) {
            self.clear_gap();
            self.notice = Some("No draft is waiting. Nothing sent.");
            self.feedback = Some(Cue::Closed);
            return true;
        }
        if !matches!(
            command,
            "resume draft" | "resume the draft" | "resume my draft"
        ) {
            return false;
        }
        self.expire_gap(now);
        let Some(mut draft) = self.gap.take().and_then(|g| g.draft) else {
            self.notice = Some("No voice draft is waiting. Please repeat the request.");
            self.feedback = Some(Cue::ErrorTranscribe);
            return true;
        };
        // Resuming is not approval to run a partial command, even on silence.
        draft.due = now + sequence::PAUSE_MS;
        draft.parts = vec![0];
        draft.changed = true;
        self.pending = Some(draft);
        self.sequence = Some(sequence::Mode::Together);
        self.cue = true;
        self.feedback = None;
        self.reply = None;
        self.notice =
            Some("Repeat the missed part. Say “end sequence” to send or “cancel” to discard.");
        true
    }

    /// No model can look up a job for a request it never received. Keep a
    /// specific question or an inquiry about running work on the normal path.
    pub fn local_status(&mut self, text: &str, now: u64) -> Option<Command> {
        self.expire_gap(now);
        self.gap.as_ref()?;
        if self.busy || !status_query(text) {
            return None;
        }
        Some(Command::UnsentStatus {
            resumable: self.has_draft(),
        })
    }
}

fn status_query(text: &str) -> bool {
    let plain = words::plain(text);
    let mut words = plain
        .split_whitespace()
        .skip_while(|w| matches!(*w, "uh" | "um" | "hey" | "please"));
    let request = words.by_ref().collect::<Vec<_>>().join(" ");
    if matches!(
        request.as_str(),
        "status"
            | "status update"
            | "what s the status"
            | "what is the status"
            | "how s it going"
            | "what happened"
            | "did you get that"
            | "did you hear me"
            | "did that go through"
            | "give me a status update"
            | "what s the status of my last request"
            | "what s the status of the agents"
    ) {
        return true;
    }
    // ASR can mangle both “sub-agents” and “spawn”. Require a backwards
    // reference and avoid swallowing a named topic or a compound instruction.
    [
        "what s the status on ",
        "what is the status of ",
        "what s the status of ",
    ]
    .iter()
    .any(|prefix| {
        request.strip_prefix(prefix).is_some_and(|tail| {
            tail.split_whitespace().count() <= 11
                && (tail.starts_with("the sub") || tail.starts_with("the agent"))
                && (tail.contains(" i told you to ") || tail.contains(" i asked you to "))
                && !tail
                    .split_whitespace()
                    .any(|t| matches!(t, "and" | "about" | "called" | "named" | "then"))
        })
    })
}
