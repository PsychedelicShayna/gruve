//! Remembers which timers run, so that one that was replaced or cleared changes nothing.

use gruve_events::Timer;

#[derive(Debug, Default)]
pub(crate) struct Timers {
    last_generation: u32,
    running: Vec<(Timer, u32)>,
}

impl Timers {
    pub(crate) fn is_running(&self, timer: Timer) -> bool {
        self.running.iter().any(|(running, _)| *running == timer)
    }

    /// Whether the timer was running.
    pub(crate) fn stop(&mut self, timer: Timer) -> bool {
        let was_running = self.is_running(timer);
        self.running.retain(|(running, _)| *running != timer);
        was_running
    }

    /// Returns the generation that tells this start from every other one.
    pub(crate) fn start(&mut self, timer: Timer) -> u32 {
        self.stop(timer);
        self.last_generation += 1;
        self.running.push((timer, self.last_generation));
        self.last_generation
    }

    /// Whether this timer is still wanted. It is gone afterwards.
    pub(crate) fn take_fired(&mut self, timer: Timer, generation: u32) -> bool {
        let is_current = self.running.contains(&(timer, generation));
        if is_current {
            self.stop(timer);
        }
        is_current
    }
}
