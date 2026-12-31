//! Realtime transcripts replace their speaker's turn. The writing backend
//! instead streams text deltas for a message. Never forward non-text blocks.
use gruve_events::{LiveCaption, LiveSource};
use serde_json::Value;
use std::collections::VecDeque;

const TURN_BYTES: usize = 64 * 1024;
const CALL_BYTES: usize = 256 * 1024;
const TURNS: usize = 512;

fn tail(text: &str) -> &str {
    &text[text.ceil_char_boundary(text.len().saturating_sub(TURN_BYTES))..]
}

#[derive(Default)]
pub(crate) struct Buffer {
    turns: VecDeque<LiveCaption>,
    bytes: usize,
}

impl Buffer {
    pub fn snapshot(&self) -> Vec<LiveCaption> {
        self.turns.iter().cloned().collect()
    }

    /// Even if a backchannel splits a sentence, replace the original row.
    pub fn set(&mut self, next: LiveCaption) -> bool {
        let prior = self.turns.iter().rposition(|row| row.source == next.source);
        if let Some(i) = prior
            && self.turns[i].turn >= next.turn
        {
            let before = &self.turns[i];
            if before.turn > next.turn || before.settled && !next.settled || before == &next {
                return false;
            }
            self.bytes -= before.text.len();
            self.bytes += next.text.len();
            if next.text.is_empty() {
                self.turns.remove(i);
            } else {
                self.turns[i] = next;
            }
        } else if !next.text.is_empty() {
            self.bytes += next.text.len();
            self.turns.push_back(next);
        } else {
            return false;
        }
        while self.bytes > CALL_BYTES || self.turns.len() > TURNS {
            self.bytes -= self.turns.pop_front().unwrap().text.len();
        }
        true
    }

    pub fn clear(&mut self) {
        self.turns.clear();
        self.bytes = 0;
    }
}

/// Keep a watermark per speaker, even when an empty final withdraws a draft.
#[derive(Default)]
pub(super) struct Transcripts {
    turns: [Option<(u64, bool)>; 2],
    writing: Option<Writing>,
    delegated: bool,
    responses: u64,
}

struct Writing {
    id: String,
    text: String,
    block: usize,
}

impl Transcripts {
    pub fn speech(&mut self, frame: &Value) -> Option<LiveCaption> {
        let (index, source) = match frame["role"].as_str()? {
            "user" => (0, LiveSource::User),
            "assistant" => (1, LiveSource::Assistant),
            _ => return None,
        };
        let turn = frame["turn"].as_u64()?;
        let settled = frame["final"].as_bool()?;
        let text = frame["text"].as_str()?;
        if self.turns[index].is_some_and(|(n, done)| turn < n || turn == n && done && !settled) {
            return None;
        }
        if !settled && text.trim().is_empty() {
            return None;
        }
        self.turns[index] = Some((turn, settled));
        Some(LiveCaption {
            source,
            turn,
            speaker: String::new(),
            text: tail(text.trim()).to_owned(),
            settled,
        })
    }

    /// Subscribe only to public answer text for a Live delegation consumed
    /// in this call. A previous job or a second operator can also be running.
    pub fn backend(&mut self, frame: &Value) -> Option<LiveCaption> {
        let message = &frame["message"];
        let kind = frame["type"].as_str()?;
        if matches!(kind, "agent_end" | "agent_pause") {
            self.delegated = false;
            return self.finish(None);
        }
        if kind == "message_start"
            && message["role"] == "custom"
            && message["customType"] == "live-delegation"
        {
            self.delegated = true;
            return None;
        }
        if !self.delegated || message["role"] != "assistant" {
            return None;
        }
        let id = frame["messageId"].as_str()?;
        if kind == "message_start" {
            self.responses += 1;
            self.writing = Some(Writing {
                id: id.into(),
                text: String::new(),
                block: 0,
            });
            return None;
        }
        let draft = self.writing.as_mut().filter(|draft| draft.id == id)?;
        if kind == "message_end" {
            let mut text = String::new();
            if !matches!(message["stopReason"].as_str(), Some("aborted" | "error")) {
                for part in message["content"].as_array().into_iter().flatten() {
                    if part["type"] == "text"
                        && let Some(value) = part["text"].as_str()
                    {
                        text.push_str(tail(value));
                        trim(&mut text);
                    }
                }
            }
            return self.finish(Some(text));
        }
        if kind != "message_update" {
            return None;
        }
        let event = &frame["assistantMessageEvent"];
        match event["type"].as_str()? {
            "text_start" => {
                draft.block = draft.text.len();
                return None;
            }
            "text_delta" => draft.text.push_str(tail(event["delta"].as_str()?)),
            "text_end" => {
                let value = tail(event["content"].as_str()?);
                if &draft.text[draft.block..] == value {
                    return None;
                }
                draft.text.truncate(draft.block);
                draft.text.push_str(value);
            }
            _ => return None,
        }
        let cut = trim(&mut draft.text);
        draft.block = draft.block.saturating_sub(cut);
        Some(LiveCaption {
            source: LiveSource::Backend,
            turn: self.responses,
            speaker: String::new(),
            text: draft.text.clone(),
            settled: false,
        })
    }

    fn finish(&mut self, text: Option<String>) -> Option<LiveCaption> {
        let writing = self.writing.take()?;
        let text = text.unwrap_or(writing.text);
        Some(LiveCaption {
            source: LiveSource::Backend,
            turn: self.responses,
            speaker: String::new(),
            text: text.trim().to_owned(),
            settled: true,
        })
    }
}

fn trim(s: &mut String) -> usize {
    let cut = s.len() - tail(s).len();
    if cut > 0 {
        s.drain(..cut);
    }
    cut
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn say(role: &str, n: u64, text: &str, done: bool) -> Value {
        json!({"role":role,"turn":n,"text":text,"final":done,"type":"live_transcript"})
    }

    #[test]
    fn corrections_replace_their_speaker_even_across_interruptions() {
        let mut state = Transcripts::default();
        let mut history = Buffer::default();
        for event in [
            say("user", 1, "Please take", false),
            say("assistant", 1, "Mm-hmm.", true),
            say("user", 1, "Please take two steps", false),
            say("user", 1, "Please take three steps.", true),
        ] {
            assert!(history.set(state.speech(&event).unwrap()));
        }
        let turns = history.snapshot();
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0].text, "Please take three steps.");
        assert_eq!(turns[1].text, "Mm-hmm.");
        assert!(state.speech(&say("user", 1, "old", false)).is_none());
        assert!(state.speech(&say("user", 0, "stale", true)).is_none());
        assert!(state.speech(&say("system", 2, "unrelated", true)).is_none());
        assert!(history.set(state.speech(&say("user", 2, "abandoned", false)).unwrap()));
        assert!(history.set(state.speech(&say("user", 2, "", true)).unwrap()));
        assert_eq!(history.snapshot(), turns);
        assert!(state.speech(&say("user", 2, "abandoned", false)).is_none());
    }

    #[test]
    fn preview_memory_is_bounded_on_long_multilingual_calls() {
        let mut state = Transcripts::default();
        let mut history = Buffer::default();
        let message = "語".repeat(TURN_BYTES / 2);
        for i in 0..9 {
            let part = state.speech(&say("user", i, &message, true)).unwrap();
            assert!(part.text.len() <= TURN_BYTES);
            assert!(message.ends_with(&part.text));
            history.set(part);
        }
        assert!(history.bytes <= CALL_BYTES);
        for i in 9..700 {
            history.set(state.speech(&say("user", i, "Hi.", true)).unwrap());
        }
        assert_eq!(history.snapshot().len(), TURNS);
        history.clear();
        assert!(history.snapshot().is_empty() && history.bytes == 0);
    }

    #[test]
    fn only_handed_off_visible_text_can_become_a_written_caption() {
        let mut state = Transcripts::default();
        let start = json!({"type":"message_start","messageId":"a","message":{"role":"assistant"}});
        let part = |kind: &str, value: &str| {
            json!({"type":"message_update","messageId":"a","message":{"role":"assistant"},
                       "assistantMessageEvent":{"type":kind,"delta":value}})
        };
        assert!(state.backend(&start).is_none());
        assert!(state.backend(&part("text_delta", "prior job")).is_none());
        let delegation = json!({"type":"message_start","message":{"role":"custom","customType":"live-delegation"}});
        state.backend(&delegation);
        state.backend(&start);
        assert!(
            state
                .backend(&part("thinking_delta", "test marker"))
                .is_none()
        );
        assert!(state.backend(&part("toolcall_delta", "test arg")).is_none());
        assert_eq!(state.backend(&part("text_delta", "wr")).unwrap().text, "wr");
        assert_eq!(
            state.backend(&part("text_delta", "iting")).unwrap().text,
            "writing"
        );
        let end = json!({"type":"message_end","messageId":"a","message":{"role":"assistant",
           "content":[{"type":"text","text":"written"},{"type":"toolCall","text":"do not show"}]}});
        let last = state.backend(&end).unwrap();
        assert!(last.settled && last.text == "written");
        state.backend(&json!({"type":"agent_end"}));
        state.backend(&start);
        assert!(state.backend(&part("text_delta", "late")).is_none());
    }
}
