//! Ending things on purpose: stop, and a fresh conversation.

use gruve_events::{Cue, Effect, Problem, State, Timer};

use crate::Machine;
use crate::turn::AgentState;

/// How far a fresh conversation has come.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Fresh {
    #[default]
    NotWanted,
    /// To be opened before the next order goes out.
    Wanted,
    Opening,
}

impl Machine {
    /// Ends whatever the assistant does, and forgets what it was sent.
    fn stop_turn(&mut self) {
        let is_busy = self.turn.is_open() || !self.turn.prompts.is_empty();
        if !is_busy {
            return;
        }

        self.act(Effect::StopAgent);
        for prompted in self.leave_turn(|_| true) {
            self.clear_timer(Timer::Accept(prompted.prompt));
        }
    }

    /// Nobody waits for the program any more, so it may fail unheard. The next order starts it
    /// with the full time.
    pub(crate) fn stop_waiting_for_start(&mut self) {
        if self.turn.agent == AgentState::Starting {
            self.turn.agent = AgentState::Down;
            self.clear_timer(Timer::Start);
        }
    }

    /// Nobody has to be reminded of a matter that is over.
    fn forget_news(&mut self) {
        self.turn.quiet_news.clear();
        self.turn.unsent_news.clear();
        self.turn.news_is_due = false;
    }

    /// Nobody waits for the fresh conversation any more, so opening it may fail unheard. The next
    /// order asks for it again, because it must not reach the old one.
    fn stop_waiting_for_fresh_conversation(&mut self) {
        if self.turn.fresh == Fresh::Opening {
            self.turn.fresh = Fresh::Wanted;
            self.clear_timer(Timer::NewSession);
        }
        self.turn.fresh_failed = false;
    }

    pub(crate) fn stop_everything(&mut self) {
        self.row("T24");
        // It may even be busy with something that nobody waits for any more.
        if !matches!(self.turn.agent, AgentState::Down | AgentState::Starting) {
            self.stop_turn();
        }
        self.stop_waiting_for_start();
        self.stop_waiting_for_fresh_conversation();
        self.abandon_orders();
        self.forget_news();
        self.act(Effect::ReleaseDesk);
        self.hold(None);
        self.turn.order = None;
        self.play(Cue::Say(State::Cancelled));
        self.close_run();
    }

    pub(crate) fn start_fresh_conversation(&mut self) {
        self.row("T25");
        if self.turn.is_open() || !self.turn.prompts.is_empty() {
            self.stop_turn();
        }
        self.abandon_orders();
        self.forget_news();
        self.hold(None);
        self.turn.order = None;
        for kept in &mut self.utterances.kept {
            kept.is_mentioned = true;
        }

        // One that is still opening is as empty as a second one would be.
        if self.turn.fresh != Fresh::Opening {
            self.turn.fresh = Fresh::Wanted;
            self.turn.fresh_failed = false;
            if self.turn.agent == AgentState::Idle {
                self.open_fresh_conversation();
            }
        }
    }

    /// Nothing else was said, so a nod tells that it was understood.
    pub(crate) fn confirm_fresh_conversation(&mut self) {
        self.play(Cue::Say(State::Yes));
    }

    pub(crate) fn open_fresh_conversation(&mut self) {
        self.turn.fresh = Fresh::Opening;
        self.turn.fresh_seq = Some(self.seq);
        self.act(Effect::NewSession);
        self.start_timer(Timer::NewSession, self.limits.new_session);
    }

    pub(crate) fn fresh_conversation_done(&mut self, ok: bool) {
        // An answer about an earlier attempt says nothing about this one.
        if self.turn.fresh != Fresh::Opening || self.cause != self.turn.fresh_seq {
            return;
        }
        if !ok {
            return self.fresh_conversation_failed();
        }

        self.clear_timer(Timer::NewSession);
        self.turn.fresh = Fresh::NotWanted;
        self.turn.fresh_failed = false;
    }

    /// The order that waits must not reach the old conversation. A restarted program gets a
    /// second chance; after that the order is kept.
    pub(crate) fn fresh_conversation_failed(&mut self) {
        self.row("T26");
        self.clear_timer(Timer::NewSession);
        self.turn.fresh = Fresh::Wanted;
        self.turn.agent = AgentState::Down;

        if self.turn.fresh_failed {
            self.turn.fresh_failed = false;
            let what_happened = "A fresh conversation could not be opened.";
            self.give_up_waiting(Problem::Agent, what_happened);
        } else {
            self.turn.fresh_failed = true;
            self.wake_agent();
        }
    }
}
