//! Tells what becomes of one order, in plain words.
//!
//! The sounds are new to the person, so each is explained as it is heard. The notes of the
//! assistant are for reading only, because there is no voice yet.

use gruve_events::{Command, Event, Line, Report, Rest, State, Tool, UttId};
use gruve_sound::meaning;

/// Which order it is about.
enum Subject {
    /// The one that begins with this event.
    TypedAt(u64),
    Order(UttId),
}

pub struct Story {
    subject: Subject,
    is_at_rest: bool,
    is_run_open: bool,
    is_turn_open: bool,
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
    fn about(subject: Subject, is_at_rest: bool) -> Story {
        Story {
            subject,
            is_at_rest,
            is_run_open: false,
            is_turn_open: false,
            is_waiting_for_them: false,
        }
    }

    /// `seq` is the number of the event `typed`.
    pub fn of_typed(seq: u64) -> Story {
        Story::about(Subject::TypedAt(seq), false)
    }

    /// An order that was kept and has been sent again.
    pub fn of_kept(utt: UttId) -> Story {
        Story::about(Subject::Order(utt), true)
    }

    fn is_about(&self, utt: UttId) -> bool {
        matches!(self.subject, Subject::Order(its_utt) if its_utt == utt)
    }

    /// Whether nothing more will happen without the person. What was just decided can still be
    /// on its way as a sound, so this only counts once it has been quiet for a moment.
    pub fn is_over(&self) -> bool {
        self.is_at_rest && !self.is_turn_open && (!self.is_run_open || self.is_waiting_for_them)
    }

    /// What to say at the end.
    pub fn find_last_words(&self) -> Option<String> {
        let words = "The assistant waits for you. Answer with: gruve-converse say \"…\"";
        self.is_waiting_for_them.then(|| words.to_owned())
    }

    fn follow_event(&mut self, seq_of_cause: Option<u64>, event: &Event) {
        match event {
            Event::UttBegan { utt, .. } => {
                if matches!(self.subject, Subject::TypedAt(seq) if seq_of_cause == Some(seq)) {
                    self.subject = Subject::Order(*utt);
                }
            }
            Event::UttStage { utt, .. } if self.is_about(*utt) => self.is_at_rest = false,
            Event::UttRest { utt, .. } if self.is_about(*utt) => self.is_at_rest = true,
            Event::RunOpen { open } => self.is_run_open = *open,
            Event::Held { report } => self.is_waiting_for_them = report.is_some(),
            Event::TurnStarted => self.is_turn_open = true,
            // Nothing more is heard of a turn that was stopped.
            Event::TurnEnded { .. }
            | Event::AgentDown { .. }
            | Event::User {
                command: Command::Stop,
            } => self.is_turn_open = false,
            _ => {}
        }
    }

    fn describe(&self, event: &Event) -> Option<String> {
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
            } if self.is_about(*utt) => Some(format!("Kept as order {}.", utt.0)),
            _ => None,
        }
    }

    /// Takes the next line of the conversation, and returns what to print about it.
    pub fn follow(&mut self, line: &Line) -> Option<String> {
        match line {
            Line::Event(envelope) => {
                self.follow_event(envelope.cause, &envelope.event);
                self.describe(&envelope.event)
            }
            Line::Snapshot { snapshot, .. } => {
                self.is_run_open = snapshot.run_open;
                if let Subject::Order(utt) = self.subject {
                    self.is_at_rest = !snapshot.utterances.iter().any(|open| open.utt == utt);
                }
                None
            }
        }
    }
}
