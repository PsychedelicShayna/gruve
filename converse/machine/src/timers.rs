//! Remembers which timers run, so that one that was replaced or cleared changes nothing.

use gruve_events::Timer;

#[derive(Debug, Default)]
pub(crate) struct Timers {
    last_generation: u32,
    running: Vec<Running>,
}

#[derive(Debug)]
struct Running {
    timer: Timer,
    generation: u32,
    /// The sample at which it fires, if it counts audio.
    until: Option<u64>,
}

impl Timers {
    pub(crate) fn is_running(&self, timer: Timer) -> bool {
        self.running.iter().any(|it| it.timer == timer)
    }

    /// Whether the timer was running.
    pub(crate) fn stop(&mut self, timer: Timer) -> bool {
        let was_running = self.is_running(timer);
        self.running.retain(|it| it.timer != timer);
        was_running
    }

    /// Returns the generation that tells this start from every other one.
    pub(crate) fn start(&mut self, timer: Timer, until: Option<u64>) -> u32 {
        self.stop(timer);
        self.last_generation += 1;
        self.running.push(Running {
            timer,
            generation: self.last_generation,
            until,
        });
        self.last_generation
    }

    /// Whether this timer is still wanted, and the sample for which it waited. It is gone afterwards.
    pub(crate) fn take_fired(&mut self, timer: Timer, generation: u32) -> Option<Option<u64>> {
        let is_it = |it: &Running| it.timer == timer && it.generation == generation;
        let place = self.running.iter().position(is_it)?;
        Some(self.running.remove(place).until)
    }
}
