//! A run lasts from an accepted order until nothing is pending. It ends with one closing sound.

use gruve_events::{Cue, Effect, Event, Timer};

use crate::Machine;
use crate::turn::AgentState;

#[derive(Debug, Default)]
pub(crate) struct Run {
    pub(crate) open: bool,
    /// When a sound was last played.
    pub(crate) played_ms: u64,
    /// When the assistant, a worker or the voice last showed a sign of life.
    pub(crate) active_ms: u64,
    ticking_since_ms: u64,
    players_are_paused: bool,
}

impl Machine {
    pub(crate) fn pause_media(&mut self) {
        if !self.run.players_are_paused {
            self.run.players_are_paused = true;
            self.act(Effect::PauseMedia);
        }
    }

    /// Players go on, unless GRUVE speaks. The end of its speech asks again.
    pub(crate) fn resume_media(&mut self) {
        if self.run.players_are_paused && !self.is_speaking() {
            self.run.players_are_paused = false;
            self.act(Effect::ResumeMedia);
        }
    }

    pub(crate) fn start_ticking(&mut self) {
        self.run.ticking_since_ms = self.now_ms;
        self.start_timer(Timer::Tick, self.limits.tick);
    }

    /// Notes that work goes on, and makes sure that a long silence will be broken.
    pub(crate) fn note_activity(&mut self) {
        self.run.active_ms = self.now_ms;
        if self.run.open && !self.timers.is_running(Timer::Tick) {
            self.start_ticking();
        }
    }

    pub(crate) fn tick(&mut self) {
        let is_waited_for = self.run.open || self.utterances.any_unsent();
        if !is_waited_for || self.has_passed(self.limits.active, self.run.active_ms) {
            return;
        }

        self.row("T23");
        if self.run.played_ms <= self.run.ticking_since_ms && !self.is_speaking() {
            self.play(Cue::Working);
        }
        self.run.ticking_since_ms = self.now_ms;
        self.start_timer(Timer::Tick, self.limits.tick_again);
    }

    pub(crate) fn open_run(&mut self) {
        if !self.run.open {
            self.run.open = true;
            self.emit(Event::RunOpen { open: true });
        }
    }

    /// Whoever calls this has played the closing sound, or knows that none is needed.
    pub(crate) fn close_run(&mut self) {
        if self.run.open {
            self.run.open = false;
            self.emit(Event::RunOpen { open: false });
        }
        self.clear_timer(Timer::Tick);
        self.resume_media();
    }

    /// Whether anything can still happen without a new order. What an earlier conversation
    /// left running does not count.
    fn is_anything_pending(&self) -> bool {
        self.held.is_some()
            || !self.asks.open.is_empty()
            || self.is_speaking()
            || self.is_a_worker_running()
            || self.utterances.any_open()
            || !self.turn.unsent_news.is_empty()
            || matches!(self.turn.agent, AgentState::Asked | AgentState::Running)
            || self.turn.is_awaiting_a_prompt()
    }

    /// Without an ear no window can open, so the last sound was already the closing one (E26,
    /// 5.6).
    pub(crate) fn close_run_that_nobody_can_answer(&mut self) {
        if self.run.open && !self.is_anything_pending() {
            self.row("close.silent");
            self.close_run();
        }
        if !self.run.open && !self.utterances.any_unsent() {
            self.clear_timer(Timer::Tick);
        }
    }
}
