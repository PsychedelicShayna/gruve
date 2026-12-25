//! Tells what becomes of one order, in plain words.
//!
//! The sounds are new to the person, so each is explained as it is heard. The notes of the
//! assistant are for reading only, and what it says aloud can be read too.

use gruve_events::{Envelope, Event, Line, Report, Rest, State, Tool};
use gruve_sound::meaning;

/// What `say` prints about everything that happens after an order.
pub struct Story {
    /// The number of the event that began it.
    begun_by: u64,
    /// The newest number whose event has arrived here, or is contained in a snapshot that has.
    last_seen: u64,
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
            last_seen: 0,
            is_waiting_for_them: false,
        }
    }

    /// Whether everything up to that number has been told.
    pub fn has_reached(&self, seq: u64) -> bool {
        self.last_seen >= seq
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
                tool: Tool::Speak { text, .. },
                ..
            } if !text.is_empty() => Some(format!("Assistant, aloud: {text}")),
            Event::ToolCall {
                tool: Tool::Delegate {
                    task, stop: false, ..
                },
                ..
            } => Some(format!("Assistant wants a worker to do this: {task}")),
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

    /// Takes the next line of the conversation, and returns what to print about it. The first
    /// snapshot is not a part of the story, so leave it out.
    pub fn follow(&mut self, line: &Line) -> Option<String> {
        let Envelope { seq, event, .. } = match line {
            Line::Event(envelope) => envelope,
            Line::Snapshot { snapshot, .. } => {
                self.last_seen = snapshot.seq;
                self.is_waiting_for_them = snapshot.held.is_some();
                return Some("(It went too fast. Something is missing here.)".to_owned());
            }
        };

        self.last_seen = *seq;
        if *seq < self.begun_by {
            return None;
        }
        if let Event::Held { report } = event {
            self.is_waiting_for_them = report.is_some();
        }
        Story::describe(event)
    }
}
