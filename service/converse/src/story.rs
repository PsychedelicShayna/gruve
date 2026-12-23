//! Tells what becomes of one order, in plain words.
//!
//! The sounds are new to the person, so each is explained as it is heard. The notes of the
//! assistant are for reading only, because there is no voice yet.

use gruve_events::{Envelope, Event, Line, Report, Rest, State, Tool};
use gruve_sound::meaning;

/// What `say` prints about everything that happens after an order.
pub struct Story {
    /// The number of the event that began it.
    begun_by: u64,
    last_seen: u64,
    has_gap: bool,
    has_found_order: bool,
    /// The assistant said during this story that it waits for the person. What it held before
    /// is no part of it.
    is_waiting_for_them: bool,
}

fn name_state(state: State) -> String {
    // The name of its sound without the family: `needs_input` from `say.needs_input`.
    let cue = gruve_events::Cue::Say(state).name();
    cue.trim_start_matches("say.").replace('_', " ")
}

impl Story {
    /// `seq` is the number of the event `typed` or `kept.chosen`.
    pub fn begun_by(seq: u64) -> Story {
        Story {
            begun_by: seq,
            last_seen: seq - 1,
            has_gap: false,
            has_found_order: false,
            is_waiting_for_them: false,
        }
    }

    /// Whether the event that began it was not about any order, for example because a kept one
    /// has gone meanwhile.
    pub fn is_about_nothing(&self) -> bool {
        !self.has_found_order && !self.has_gap
    }

    /// What to say at the end.
    pub fn find_last_words(&self) -> Option<&'static str> {
        self.is_waiting_for_them
            .then_some("The assistant waits for you. Answer with: gruve-converse say \"…\"")
    }

    fn describe(event: &Event) -> Option<String> {
        match event {
            Event::CuePlayed { cue } => Some(format!("♪ {}", meaning(*cue))),
            Event::ToolCall {
                tool: Tool::Report(Report { state, note }),
                ..
            } => Some(format!("Assistant ({}): {note}", name_state(*state))),
            Event::ToolCall {
                tool: Tool::Delegate {
                    task, stop: false, ..
                },
                ..
            } => Some(format!("Assistant asks a worker: {task}")),
            Event::WorkerDone { report, .. } => Some(format!("Worker: {report}.")),
            Event::Notice { text, hint, .. } => Some(match hint {
                Some(hint) => format!("{text} (To do that: gruve-converse say \"{hint}\")"),
                None => text.clone(),
            }),
            Event::UttRest {
                utt,
                rest: Rest::Kept(_),
            } => Some(format!("Kept as order {}.", utt.0)),
            _ => None,
        }
    }

    /// Takes the next line of the conversation, and returns what to print about it.
    pub fn follow(&mut self, line: &Line) -> Option<String> {
        // How things stood before is no part of it.
        let Line::Event(Envelope {
            seq, cause, event, ..
        }) = line
        else {
            return None;
        };

        self.has_gap |= *seq != self.last_seen + 1;
        self.last_seen = *seq;
        match event {
            Event::UttBegan { .. } | Event::UttStage { .. } | Event::UttRest { .. } => {
                self.has_found_order |= *cause == Some(self.begun_by);
            }
            Event::Held { report } => self.is_waiting_for_them = report.is_some(),
            _ => {}
        }
        Story::describe(event)
    }
}
