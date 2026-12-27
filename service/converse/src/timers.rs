//! The timers that the machine has set, on two clocks.
//!
//! Timers about speech count microphone samples, so that a delay in recognition does not look
//! like silence. While nobody listens, that clock stands still and so do they.

use std::time::Duration;

use gruve_events::{Clock, Event, Timer};
use gruve_journal::SAMPLE_RATE;

/// One moment on both clocks.
#[derive(Clone, Copy, Debug)]
pub struct Moment {
    pub mono_ms: u64,
    /// The newest microphone sample.
    pub sample: u64,
}

struct Running {
    timer: Timer,
    /// Tells this start of the timer from every other one.
    generation: u32,
    clock: Clock,
    /// Milliseconds or samples, depending on the clock.
    due: u64,
    /// The event for which the machine set it.
    cause: u64,
}

impl Running {
    fn is_due(&self, now: Moment) -> bool {
        match self.clock {
            Clock::Mono => self.due <= now.mono_ms,
            Clock::Audio => self.due <= now.sample,
        }
    }
}

#[derive(Default)]
pub struct Timers {
    running: Vec<Running>,
}

impl Timers {
    /// Replaces a timer of the same name.
    pub fn set(
        &mut self,
        timer: Timer,
        generation: u32,
        clock: Clock,
        after: Duration,
        from: Moment,
        cause: u64,
    ) {
        self.clear(timer);

        let after_ms = after.as_millis() as u64;
        let due = match clock {
            Clock::Mono => from.mono_ms + after_ms,
            Clock::Audio => from.sample + after_ms * u64::from(SAMPLE_RATE) / 1000,
        };
        self.running.push(Running {
            timer,
            generation,
            clock,
            due,
            cause,
        });
    }

    pub fn clear(&mut self, timer: Timer) {
        self.running.retain(|running| running.timer != timer);
    }

    /// Whether the machine still expects something from GRUVE's own parts. It waits for nothing
    /// without a time limit, so the timers tell. A tick only says that it goes on, and the others
    /// wait for the person.
    pub fn is_anything_awaited(&self) -> bool {
        self.running.iter().any(|running| {
            matches!(
                running.timer,
                Timer::Segment(_)
                    | Timer::Settle(_)
                    | Timer::Whole(_)
                    | Timer::Check(_)
                    | Timer::Accept(_)
                    | Timer::First(_)
                    | Timer::Start
                    | Timer::Silent
                    | Timer::NewSession
                    | Timer::Compact
                    | Timer::FirstAudio(_)
                    | Timer::VoiceStall(_)
            )
        })
    }

    /// When the next timer on the wall clock is due.
    pub fn find_next_due_ms(&self) -> Option<u64> {
        self.running
            .iter()
            .filter(|running| running.clock == Clock::Mono)
            .map(|running| running.due)
            .min()
    }

    /// Takes out one timer that is due, and the event that set it. A timer about speech counts only
    /// up to the sample before which the conversation knows of all speech, or else it would take a
    /// word that nobody has noticed yet for silence. On the same clock, the
    /// earliest goes first.
    pub fn take_due(&mut self, now: Moment) -> Option<(Event, u64)> {
        let (place, _) = self
            .running
            .iter()
            .enumerate()
            .filter(|(_, running)| running.is_due(now))
            .min_by_key(|(_, running)| running.due)?;
        let due = self.running.remove(place);

        let fired = Event::TimerFired {
            timer: due.timer,
            generation: due.generation,
        };
        Some((fired, due.cause))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: Moment = Moment {
        mono_ms: 5_000,
        sample: 0,
    };

    fn at(mono_ms: u64, sample: u64) -> Moment {
        Moment { mono_ms, sample }
    }

    fn fired(timer: Timer, generation: u32) -> Event {
        Event::TimerFired { timer, generation }
    }

    #[test]
    fn a_timer_fires_once_and_the_earliest_goes_first() {
        let mut timers = Timers::default();
        let seconds = Duration::from_secs;
        timers.set(Timer::Tick, 1, Clock::Mono, seconds(20), START, 7);
        timers.set(Timer::Start, 2, Clock::Mono, seconds(10), START, 8);

        assert_eq!(timers.find_next_due_ms(), Some(15_000));
        assert_eq!(timers.take_due(at(14_999, 0)), None);
        assert_eq!(
            timers.take_due(at(30_000, 0)),
            Some((fired(Timer::Start, 2), 8))
        );
        assert_eq!(
            timers.take_due(at(30_000, 0)),
            Some((fired(Timer::Tick, 1), 7))
        );
        assert_eq!(timers.take_due(at(30_000, 0)), None);
    }

    #[test]
    fn a_new_start_replaces_the_old_one_and_clearing_ends_it() {
        let mut timers = Timers::default();
        let second = Duration::from_secs(1);
        timers.set(Timer::Tick, 1, Clock::Mono, second, START, 7);
        timers.set(Timer::Tick, 2, Clock::Mono, second * 3, START, 8);
        assert_eq!(timers.take_due(at(7_000, 0)), None);
        assert_eq!(
            timers.take_due(at(8_000, 0)),
            Some((fired(Timer::Tick, 2), 8))
        );

        timers.set(Timer::Tick, 3, Clock::Mono, second, START, 9);
        timers.clear(Timer::Tick);
        assert_eq!(timers.find_next_due_ms(), None);
        assert_eq!(timers.take_due(at(60_000, 0)), None);
    }

    #[test]
    fn a_tick_is_nothing_to_wait_for() {
        let mut timers = Timers::default();
        let second = Duration::from_secs(1);
        timers.set(Timer::Tick, 1, Clock::Mono, second, START, 7);
        assert!(!timers.is_anything_awaited());

        timers.set(Timer::Silent, 2, Clock::Mono, second, START, 8);
        assert!(timers.is_anything_awaited());
        timers.clear(Timer::Silent);
        assert!(!timers.is_anything_awaited());
    }

    #[test]
    fn a_timer_about_speech_waits_for_samples_and_not_for_time() {
        let mut timers = Timers::default();
        let two_seconds = Duration::from_secs(2);
        timers.set(Timer::EndPhrase, 1, Clock::Audio, two_seconds, START, 7);

        assert_eq!(timers.find_next_due_ms(), None);
        assert_eq!(timers.take_due(at(3_600_000, 31_999)), None);
        assert_eq!(
            timers.take_due(at(5_000, 32_000)),
            Some((fired(Timer::EndPhrase, 1), 7))
        );
    }
}
