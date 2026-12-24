//! What each report of the assistant does: a sound, a listening rule and an answer.

use gruve_events::{CallId, Cue, Purpose, Report, State, Window, Words};

use crate::Machine;
use crate::workers::worker_name;

fn name_row(state: State) -> &'static str {
    match state {
        State::Received => "report.received",
        State::Progress => "report.progress",
        State::Yes => "report.yes",
        State::No => "report.no",
        State::Holding => "report.holding",
        State::NeedsInput => "report.needs_input",
        State::Unclear => "report.unclear",
        State::Declined => "report.declined",
        State::Failed => "report.failed",
        State::Cancelled => "report.cancelled",
        State::Complete => "report.complete",
    }
}

/// What the assistant is told after its report.
fn describe_consequence(state: State) -> &'static str {
    match state {
        State::Received | State::Progress => "Noted.",
        State::Yes | State::No => {
            "They know. If they answer, it arrives as your next message. End your turn."
        }
        State::Holding => {
            "They know you are holding it. Their instructions arrive as your next message. \
             End your turn."
        }
        State::NeedsInput | State::Unclear => {
            "They have been asked. Their answer arrives as your next message. End your turn."
        }
        State::Declined | State::Failed => {
            "They know. If they ask why, it arrives as your next message. End your turn."
        }
        State::Cancelled | State::Complete => "Noted. End your turn.",
    }
}

impl Machine {
    /// "Complete" is a claim that GRUVE can check. Returns why it cannot be true yet.
    fn find_unfinished_business(&self) -> Option<String> {
        if let Some(worker) = self.find_running_worker() {
            let name = worker_name(worker);
            return Some(format!(
                "Worker {name} is still running. Report \"progress\", or stop it first."
            ));
        }
        if self.is_speaking() {
            return Some("They are still listening to you. End your turn.".to_owned());
        }
        if !self.asks.open.is_empty() {
            return Some(
                "They have not answered the question about the desktop yet. End your turn."
                    .to_owned(),
            );
        }
        None
    }

    /// Whether a sound would leave out what the person asked to hear.
    fn must_be_spoken(&self, state: State) -> bool {
        let is_an_answer = matches!(
            state,
            State::Yes
                | State::No
                | State::Holding
                | State::Declined
                | State::Failed
                | State::Complete
        );
        let is_owed = self
            .turn
            .order
            .as_ref()
            .is_some_and(|order| order.words == Words::Required && !order.is_spoken);
        is_an_answer && is_owed
    }

    /// Updates what is held. A new order lets go of it only when the assistant has really moved
    /// on, so that a question in between does not lose the result.
    fn update_held(&mut self, report: &Report) {
        match report.state {
            State::Holding | State::NeedsInput | State::Unclear => self.hold(Some(report.clone())),
            State::Cancelled | State::Complete => self.hold(None),
            State::Declined | State::Failed if self.held_is_answered => self.hold(None),
            _ => {}
        }
    }

    /// The same state twice for one order in one turn gives no second sound.
    fn is_news_to_them(&mut self, state: State) -> bool {
        let Some(order) = &mut self.turn.order else {
            return true;
        };
        let is_new = !order.heard.contains(&state);
        order.heard.push(state);
        is_new
    }

    /// Plays the sound of a report and lets the ear and the run follow.
    fn announce(&mut self, state: State) {
        let cue = self.is_news_to_them(state).then_some(Cue::Say(state));

        match state {
            State::Received => {}
            State::Progress => {
                if let Some(cue) = cue {
                    self.play(cue);
                }
            }
            State::Yes | State::No if self.held.is_some() => self.open_window(Window::Long, cue),
            State::Holding | State::NeedsInput | State::Unclear => {
                self.open_window(Window::Long, cue)
            }
            State::Yes | State::No | State::Declined | State::Failed => {
                self.open_window(Window::Short, cue)
            }
            State::Cancelled | State::Complete => {
                if let Some(cue) = cue.filter(|_| self.run.open) {
                    self.play(cue);
                }
                // One of several jobs can be cancelled while the others go on.
                if self.find_unfinished_business().is_none() {
                    self.row("close.reported");
                    self.close_run();
                }
            }
        }
    }

    pub(crate) fn report(&mut self, call: &CallId, report: &Report) {
        let state = report.state;
        self.row("T9");

        let mut is_spoken_instead = false;
        if self.must_be_spoken(state)
            && let Some(order) = &mut self.turn.order
        {
            order.is_acknowledged = true;
            is_spoken_instead = order.is_reminded_to_speak;
            order.is_reminded_to_speak = true;

            self.row("T19");
            if !is_spoken_instead {
                self.answer(call, "They asked to hear this. Call speak instead.", true);
                return;
            }
        }

        if state == State::Complete
            && let Some(reason) = self.find_unfinished_business()
        {
            self.answer(call, reason, true);
            return;
        }

        self.row(name_row(state));
        if let Some(order) = &mut self.turn.order {
            order.is_acknowledged = true;
        }
        if !matches!(state, State::Received | State::Progress) {
            self.turn.note_answered();
        }
        if matches!(state, State::Declined | State::Failed) {
            self.last_bad = None;
        }
        self.update_held(report);

        if is_spoken_instead {
            self.say(&report.note, Purpose::Answer);
        } else if state == State::Received {
            if self.turn.receipt_call.as_ref() != Some(call) {
                self.play_receipt();
            }
        } else {
            self.announce(state);
        }
        self.answer(call, describe_consequence(state), false);
    }
}
