//! The small line below the text: what GRUVE is doing, and what the person can say next.

use gruve_events::{Cue, State};

/// Its letters, compared with those of the text.
pub const STATUS_SIZE: f32 = 0.68;

/// The colour of the dot in front.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// It is the person's turn.
    Listening,
    /// Work goes on; nothing is expected.
    Calm,
    /// It waits for the person, or kept something for later.
    Waiting,
    /// Something broke.
    Broken,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StatusLine {
    pub tone: Tone,
    pub text: String,
    /// What to say next.
    pub hint: Option<String>,
    /// A line around the panel: speech counts without a wake word.
    pub is_outlined: bool,
    /// Begin and end of a short period in which an answer counts.
    pub closes: Option<(u64, u64)>,
}

impl StatusLine {
    pub fn new(tone: Tone, text: impl Into<String>) -> StatusLine {
        StatusLine {
            tone,
            text: text.into(),
            hint: None,
            is_outlined: false,
            closes: None,
        }
    }

    pub fn with_hint(self, hint: impl Into<String>) -> StatusLine {
        StatusLine {
            hint: Some(hint.into()),
            ..self
        }
    }

    /// The same line in at most this many columns. The longer part loses its end, because the
    /// shorter one tells what to do or whose turn it is.
    pub fn shortened(mut self, columns: usize) -> StatusLine {
        let too_wide = self.columns() - columns as f32;
        if too_wide <= 0.0 {
            return self;
        }

        let text = &mut self.text;
        let longer = match &mut self.hint {
            Some(hint) if hint.chars().count() > text.chars().count() => hint,
            _ => text,
        };
        let too_many = (too_wide / STATUS_SIZE).ceil() as usize + 1;
        let kept = longer.chars().count().saturating_sub(too_many);
        let begin: String = longer.chars().take(kept).collect();
        *longer = format!("{}…", begin.trim_end());
        self
    }

    /// Its width in letters of the text.
    pub fn columns(&self) -> f32 {
        part_columns(&self.text) + self.hint.as_deref().map_or(0.0, part_columns)
    }
}

/// The width of one part of the line in letters of the text, with the dot or gap before it.
pub fn part_columns(part: &str) -> f32 {
    (part.chars().count() + 2) as f32 * STATUS_SIZE
}

/// What a sound means, for somebody who does not know the sounds yet.
pub fn describe_sound(cue: Cue) -> &'static str {
    match cue {
        Cue::Listening => "heard you",
        Cue::Transcribing => "recognising",
        Cue::Transcribed => "recognised",
        Cue::Sent => "sent",
        Cue::Closed => "back to sleep",
        Cue::Kept => "set aside",
        Cue::Working => "still working",
        Cue::Raw => "sent as heard",
        Cue::ErrorTranscribe => "could not recognise that",
        Cue::ErrorSend => "could not send that",
        Cue::ErrorAction => "that did not work",
        Cue::ErrorEngine => "something is broken",
        Cue::Say(State::Received) => "understood",
        Cue::Say(State::Progress) => "one step further",
        Cue::Say(State::Yes) => "yes",
        Cue::Say(State::No) => "no",
        Cue::Say(State::Holding) => "I have it",
        Cue::Say(State::NeedsInput) => "I need an answer",
        Cue::Say(State::Unclear) => "I did not understand",
        Cue::Say(State::Declined) => "I will not do that",
        Cue::Say(State::Failed) => "I could not do it",
        Cue::Say(State::Cancelled) => "stopped",
        Cue::Say(State::Complete) => "done",
        Cue::Attention => "call me when you are ready",
    }
}
