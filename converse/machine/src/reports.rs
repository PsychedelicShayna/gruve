//! What each report of the assistant does: a sound and an answer.

use gruve_events::{CallId, Cue, Report, State};

use crate::Machine;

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

    /// Plays the sound of a report and lets the run follow.
    fn announce(&mut self, state: State) {
        let closes_run = matches!(state, State::Cancelled | State::Complete);
        if self.is_news_to_them(state) && (self.run.open || !closes_run) {
            self.play(Cue::Say(state));
        }
        if closes_run {
            self.row("close.reported");
            self.close_run();
        }
    }

    /// There is no voice yet, but what it was to say need not get lost.
    pub(crate) fn show_words(&mut self, call: &CallId, text: &str) {
        let words = text.trim();
        if words.is_empty() {
            let answer =
                "There is no voice yet, and there were no words to show. End with a report.";
            return self.answer(call, answer, true);
        }

        self.notify(words);
        for prompted in &mut self.turn.prompts {
            prompted.has_worked = true;
        }
        let answer = "There is no voice yet. Your words are on their screen. End with a report.";
        self.answer(call, answer, false);
    }

    pub(crate) fn report(&mut self, call: &CallId, report: &Report) {
        let state = report.state;
        self.row("T9");
        self.row(name_row(state));
        if !matches!(state, State::Received | State::Progress) {
            self.turn.note_answered();
        }
        if matches!(state, State::Declined | State::Failed) {
            self.last_bad = None;
        }
        self.update_held(report);

        if state == State::Received {
            if self.turn.receipt_call.as_ref() != Some(call) {
                self.play_receipt();
            }
        } else {
            self.announce(state);
        }
        self.answer(call, describe_consequence(state), false);
    }
}
