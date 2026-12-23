//! The small line below the text: what GRUVE is doing, and what the person can say next.

use gruve_events::{Cue, State};

use crate::wrap::wrap_words;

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

    /// The line in rows that fit into this many columns. Nothing is left out: the person has to
    /// know exactly what they allow.
    pub(crate) fn rows(&self, columns: usize) -> Vec<StatusRow> {
        let width = (columns as f32 / STATUS_SIZE) as usize - 2;
        let mut rows: Vec<StatusRow> = split_into_rows(&self.text, width)
            .into_iter()
            .map(|text| StatusRow {
                text,
                hint: String::new(),
            })
            .collect();

        let Some(hint) = &self.hint else {
            return rows;
        };
        match rows.last_mut() {
            Some(last) if last.text.chars().count() + 2 + hint.chars().count() <= width => {
                last.hint.clone_from(hint);
            }
            _ => rows.extend(
                split_into_rows(hint, width)
                    .into_iter()
                    .map(|hint| StatusRow {
                        text: String::new(),
                        hint,
                    }),
            ),
        }
        rows
    }
}

/// One row of the status line. Either part may be empty.
#[derive(Clone, Debug, PartialEq)]
pub struct StatusRow {
    pub text: String,
    pub hint: String,
}

impl StatusRow {
    /// Its width in letters of the text.
    pub fn columns(&self) -> f32 {
        let parts = [&self.text, &self.hint].into_iter();
        parts
            .filter(|part| !part.is_empty())
            .map(|part| part_columns(part))
            .sum()
    }
}

fn split_into_rows(text: &str, width: usize) -> Vec<String> {
    let letters: Vec<char> = text
        .chars()
        .map(|letter| if letter.is_control() { ' ' } else { letter })
        .collect();
    let mut rows: Vec<String> = Vec::new();

    for (letter, cell) in letters.iter().zip(wrap_words(&letters, 0, width).cells) {
        let row = cell / width;
        rows.resize(row + 1, String::new());
        let is_swallowed = cell % width < rows[row].chars().count();
        if !is_swallowed {
            rows[row].push(*letter);
        }
    }
    rows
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
