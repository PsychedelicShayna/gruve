//! The one-word continuation of a voice paste is not a general Enter command.
//! It is spent on the first actual words, including words addressed elsewhere.
use super::{HandsFree, Moment, Piece, words};
use gruve_events::{Cue, Witness};
use std::path::Path;
use std::time::Duration;

const LIMIT_MS: u64 = 300_000;
const QUIET: u64 = 24_000; // 1.5 s at 16 kHz, not wall time while audio stalls

#[derive(Default)]
pub(super) struct Reading {
    pub expected: Option<(String, Option<u64>)>,
    open: Option<Session>,
    revoke: Option<String>,
}

struct Session {
    id: String,
    phone: Option<u64>,
    since: Moment,
    until: u64,
    after: Option<u64>,
}

pub(crate) struct Review {
    id: String,
    pub submit: bool,
}

impl Review {
    pub async fn finish(self, socket: &Path) -> bool {
        let request =
            serde_json::json!({"command":"voice-review","id":self.id,"submit":self.submit});
        let result = tokio::time::timeout(
            Duration::from_secs(2),
            crate::dictation::exchange(socket, request),
        )
        .await;
        matches!(result,Ok(Ok(r)) if r["submitted"]==true)
    }
}

impl HandsFree {
    pub fn review_open(&self) -> bool {
        self.reading.open.is_some()
    }

    pub(super) fn withdraw_review(&mut self) {
        if let Some(open) = self.reading.open.take() {
            self.reading.revoke = Some(open.id);
        }
    }

    pub fn offered(&mut self, id: Option<String>, at: Moment) {
        let Some(id) = id else {
            self.reading.open = None;
            return;
        };
        let Some((expected, phone)) = self.reading.expected.take() else {
            return;
        };
        if id != expected
            || !self.controls.submit
            || !self.listener_ready()
            || self.dictating
            || self.speaking
            || self.pending.is_some()
            || self.phone != phone
            || self.pieces.values().any(|p| !p.blocked)
        {
            self.reading.revoke = Some(id);
            return;
        }
        self.reading.open = Some(Session {
            id,
            phone,
            since: at,
            until: at.mono_ms + LIMIT_MS,
            after: None,
        });
        self.notice = Some("Pasted. Say “submit” next to send within 5 minutes.");
    }

    /// A later speech onset suspends a candidate. Rejected noise can settle
    /// back to silence, but any other words spend the permission.
    pub(super) fn review_words(
        &mut self,
        piece: &Piece,
        text: &str,
        witness: Witness,
        at: Moment,
    ) -> bool {
        let Some(review) = self.reading.open.as_ref() else {
            return false;
        };
        let plain = words::plain(text);
        if plain.is_empty() {
            if let Some(open) = self.reading.open.as_mut()
                && open.after.is_some()
            {
                open.after = piece.end.map(|end| end + QUIET);
            }
            return false;
        }
        let submit = plain == "submit";
        if !submit
            || review.after.is_some()
            || piece.began_ms < review.since.mono_ms
            || piece.from < review.since.sample
            || at.mono_ms >= review.until
            || self.phone != review.phone
            || !self.clear(piece, at.mono_ms, witness)
            || self.pending.is_some()
            || text.contains(['"', '“', '”'])
        {
            self.withdraw_review();
            return submit;
        }
        self.reading.open.as_mut().unwrap().after = piece.end.map(|end| end + QUIET);
        self.notice = Some("Heard “submit”. Waiting for quiet.");
        true
    }

    pub fn review_command(&mut self, at: Moment, speaking: bool) -> Option<Review> {
        if let Some(id) = self.reading.revoke.take() {
            return Some(Review { id, submit: false });
        }
        let review = self.reading.open.as_ref()?;
        let stale = at.mono_ms >= review.until
            || self.phone != review.phone
            || self.dictating
            || self.speaking
            || self.paused()
            || !self.listener_ready();
        if !stale
            && (speaking
                || !self.pieces.is_empty()
                || self.blocked(at.mono_ms)
                || !review.after.is_some_and(|due| at.sample >= due))
        {
            return None;
        }
        Some(Review {
            id: self.reading.open.take().unwrap().id,
            submit: !stale,
        })
    }

    pub fn submitted(&mut self, ok: bool) {
        self.feedback = Some(if ok { Cue::Sent } else { Cue::ErrorSend });
        self.notice = Some(if ok {
            "Submitted."
        } else {
            "Could not confirm Enter. Check the original window."
        });
    }
}
