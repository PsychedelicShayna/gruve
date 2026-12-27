//! What each report of the assistant does: a sound and an answer.

use gruve_events::{CallId, Cue, Purpose, Report, State};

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

    /// Whether nothing speaks against "complete" but words about another matter.
    fn is_reading_something_else(&self) -> bool {
        self.is_speaking()
            && self.turn.is_unanswered()
            && self.find_running_worker().is_none()
            && self.asks.open.is_empty()
    }

    /// The closing sound would end what they are listening to. They hear it afterwards.
    fn keep_until_silence(&mut self, call: &CallId, note: &str) {
        self.note_answered();
        self.mouth.done_meanwhile.push(note.trim().to_owned());
        let text = "They are still listening to you, and learn it afterwards. End your turn.";
        self.answer(call, text, false);
    }

    /// Tells what was done while something was read. If anything goes on by now, it is too early for
    /// the closing sound, so the notes are shown.
    pub(crate) fn tell_what_is_done(&mut self) {
        if self.is_speaking() || self.mouth.done_meanwhile.is_empty() {
            return;
        }
        let notes = std::mem::take(&mut self.mouth.done_meanwhile);
        let goes_on = self.held.is_some()
            || self.turn.is_unanswered()
            || self.turn.is_awaiting_a_prompt()
            || self.turn.has_waking_news()
            || self.utterances.any_unsent()
            || self.find_unfinished_business().is_some();
        if !goes_on {
            self.row(name_row(State::Complete));
            return self.announce(State::Complete);
        }
        let notes: Vec<_> = notes.into_iter().filter(|it| !it.is_empty()).collect();
        match notes.is_empty() {
            true => self.notify("What you ordered meanwhile is done."),
            false => self.notify(notes.join("\n")),
        }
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

    /// Plays the sound of a report and lets the run follow.
    fn announce(&mut self, state: State) {
        let may_close_run = matches!(state, State::Cancelled | State::Complete);
        if self.is_news_to_them(state) && (self.run.open || !may_close_run) {
            self.play(Cue::Say(state));
        }
        // One of several jobs can be cancelled while the others go on.
        if may_close_run && self.find_unfinished_business().is_none() {
            self.row("close.reported");
            self.close_run();
        }
    }

    /// Whoever asked for words does not get only a sound, unless it is about something else than the
    /// answer.
    fn needs_words(&self, state: State) -> bool {
        let is_answer = matches!(
            state,
            State::Yes
                | State::No
                | State::Holding
                | State::Declined
                | State::Failed
                | State::Complete
        );
        let mut order = self.turn.order.iter();
        is_answer && order.any(|it| it.wants_words && !it.is_spoken)
    }

    pub(crate) fn report(&mut self, call: &CallId, report: &Report, quiet: bool) {
        let state = report.state;
        let is_kept = state == State::Complete && self.is_reading_something_else();
        if state == State::Complete
            && !is_kept
            && let Some(reason) = self.find_unfinished_business()
        {
            self.row("T9");
            self.answer(call, reason, true);
            return;
        }
        let needs_words = self.needs_words(state);
        if let Some(order) = &mut self.turn.order
            && needs_words
            && !std::mem::replace(&mut order.is_reminded, true)
        {
            self.row("T19");
            self.answer(call, "They asked to hear this. Call speak instead.", true);
            return;
        }

        self.row("T9");
        let has_words = needs_words && !report.note.trim().is_empty();
        if is_kept && !has_words {
            return self.keep_until_silence(call, &report.note);
        }
        self.row(name_row(state));
        if let Some(order) = &mut self.turn.order {
            order.is_acknowledged = true;
        }
        if !matches!(state, State::Received | State::Progress) {
            self.note_answered();
        }
        if matches!(state, State::Declined | State::Failed) {
            self.last_bad = None;
        }
        self.update_held(report);

        let note = report.note.trim();
        if state == State::Received {
            if self.turn.receipt_call.as_ref() != Some(call) {
                self.play_receipt();
            }
        } else if has_words {
            // It was told once already, so its note is read in place of the sound.
            self.row("T19");
            // Whoever holds something offers it, so a "yes" after that is for the assistant.
            let purpose = match state {
                State::Holding => Purpose::Question,
                _ => Purpose::Answer,
            };
            if quiet {
                return self.hold_words(call, note.to_owned());
            }
            return self.speak_note(call, note, purpose);
        } else {
            self.announce(state);
        }
        self.answer(call, describe_consequence(state), false);
    }
}
