//! Ending things on purpose: stop, and a fresh conversation.

use std::time::Duration;

use gruve_events::{Compaction, Cue, Effect, Event, News, Problem, State, Timer};

use crate::Machine;
use crate::attempts::Origin;
use crate::turn::{AgentState, Untold};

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
        self.stop_agent();
        for prompted in self.leave_turn(|_| true) {
            self.clear_timer(Timer::Accept(prompted.prompt));
            if !prompted.accepted {
                self.turn.unsent_news.extend(prompted.news);
            }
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

    /// Only what workers brought back is worth telling after the matter itself is over.
    fn quieten_news(&mut self) {
        self.turn.note_all_reported();
        self.turn.unsent_news.retain(Untold::is_result);
        for item in &mut self.turn.unsent_news {
            item.wakes = false;
        }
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

    pub(crate) fn compact(&mut self) {
        if self.turn.is_open()
            || self.turn.compact_seq.is_some()
            || self.turn.fresh != Fresh::NotWanted
            || !self.turn.prompts.is_empty()
            || self.utterances.any_unsent()
        {
            self.play(Cue::Say(State::No));
            self.notify("Finish the current turn before compacting.");
            return;
        }
        if self.turn.agent == AgentState::Down {
            self.wake_agent();
        }
        self.turn.compact_seq = Some(self.seq);
        self.play(Cue::Say(State::Received));
        self.notify("Summarising this conversation.");
        // Do not queue an RPC in a process that has not finished starting.
        // If Stop arrives first, there will be nothing to withdraw.
        if self.turn.agent != AgentState::Starting {
            self.act(Effect::Compact { request: self.seq });
        }
        self.start_timer(Timer::Compact, Duration::from_secs(180));
    }

    pub(crate) fn forget_compaction(&mut self) {
        if self.turn.compact_seq.take().is_some() {
            self.clear_timer(Timer::Compact);
        }
    }

    fn cancel_compaction(&mut self) {
        if self.turn.compact_seq.is_none() {
            return;
        }
        self.forget_compaction();
        self.stop_waiting_for_start();
        // A regular turn abort does not acknowledge a separate compact RPC.
        // Keep the session file, but fence off that program and its late replies.
        self.act(Effect::CancelCompact);
        self.turn.agent = AgentState::Down;
    }

    pub(crate) fn compact_done(&mut self, result: Compaction) {
        if self.turn.compact_seq.is_none() || self.cause != self.turn.compact_seq {
            return;
        }
        self.forget_compaction();
        let (state, note) = match result {
            Compaction::Summarised => (
                State::Complete,
                "Conversation summarised. You can continue.",
            ),
            Compaction::Unneeded => (State::No, "There is nothing to compact yet."),
            Compaction::Failed => (State::Failed, "NeoPi could not compact this conversation."),
        };
        self.notify(note);
        self.play(Cue::Say(state));
    }

    pub(crate) fn compact_timed_out(&mut self) {
        self.cancel_compaction();
        self.notify("NeoPi did not confirm whether the conversation was compacted.");
        self.play(Cue::Say(State::Failed));
    }

    /// A spoken interruption arrives before the replacement message exists.
    /// Don't orphan detached tasks, even if the user adds nothing at all.
    pub(crate) fn interrupt_foreground(&mut self) {
        self.forget_speech();
        if self.turn.is_open() || !self.turn.prompts.is_empty() {
            self.stop_turn();
        }
        self.stop_waiting_for_start();
        self.abandon_orders();
        self.turn.order = None;
        if !self.turn.background && !self.is_a_worker_running() {
            self.close_run();
        }
    }

    pub(crate) fn stop_everything(&mut self) {
        self.turn.background = false;
        self.cancel_compaction();
        self.row("T24");
        self.forget_speech();
        // It may even be busy with something that nobody waits for any more.
        if !matches!(self.turn.agent, AgentState::Down | AgentState::Starting) {
            self.stop_turn();
        }
        self.stop_waiting_for_start();
        self.stop_waiting_for_fresh_conversation();
        self.abandon_orders();
        self.quieten_news();
        self.stop_all_workers();
        self.act(Effect::ReleaseDesk);
        self.refuse_all_asks();
        self.attempts.take_all_back();
        self.hold(None);
        self.turn.order = None;
        self.play(Cue::Say(State::Cancelled));
        self.close_run();
    }

    pub(crate) fn start_fresh_conversation(&mut self) {
        self.turn.background = false;
        self.cancel_compaction();
        self.row("T25");
        // The words that asked for it can be gone when GRUVE restarts, but not this.
        self.emit(Event::NewSessionWanted);
        self.forget_speech();
        if self.turn.is_open() || !self.turn.prompts.is_empty() || !self.turn.unawaited.is_empty() {
            self.stop_turn();
        }
        self.abandon_orders();
        self.quieten_news();
        self.leave_workers_behind();
        self.hold(None);
        self.turn.order = None;
        for kept in &mut self.utterances.kept {
            kept.is_mentioned = true;
        }

        for item in &mut self.turn.unsent_news {
            if let News::Worker { from_before, .. } = &mut item.news {
                *from_before = true;
                item.origin = Origin::default();
            }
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
        self.expect_nothing_more();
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
