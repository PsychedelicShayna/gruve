//! What the journal still knows of the conversation from before a restart.

use std::io;

use gruve_events::{Envelope, UttId};
use gruve_journal::Journal;

/// Each start of the computer counts its milliseconds from the beginning. This moves the times from
/// before, so that none is later than one that came after it, or than now.
pub fn straighten_times(history: &mut [Envelope], now_ms: u64) {
    let mut next_ms = now_ms;
    let mut shift_ms = 0;
    for envelope in history.iter_mut().rev() {
        let time_ms = envelope.mono_ms;
        if time_ms.saturating_sub(shift_ms) > next_ms {
            shift_ms = time_ms - next_ms;
        }
        envelope.mono_ms = time_ms.saturating_sub(shift_ms);
        next_ms = envelope.mono_ms;
    }
}

/// Everything that happened, and the orders whose words or recording are still there.
pub fn recall(journal: &Journal, now_ms: u64) -> io::Result<(Vec<Envelope>, Vec<UttId>)> {
    let mut history = journal.history()?;
    straighten_times(&mut history, now_ms);
    let orders = journal.orders().map(|order| order.utt).collect();
    Ok((history, orders))
}

#[cfg(test)]
mod tests {
    use gruve_events::{Event, VERSION};

    use super::*;

    fn straighten(times: &[u64], now_ms: u64) -> Vec<u64> {
        let number = |(place, mono_ms): (usize, &u64)| Envelope {
            v: VERSION,
            seq: place as u64 + 1,
            mono_ms: *mono_ms,
            audio: 0,
            cause: None,
            event: Event::AgentAlive,
        };
        let mut history: Vec<_> = times.iter().enumerate().map(number).collect();
        straighten_times(&mut history, now_ms);
        history.iter().map(|it| it.mono_ms).collect()
    }

    #[test]
    fn times_of_the_same_life_stay() {
        assert_eq!(straighten(&[5, 7, 7, 20], 30), [5, 7, 7, 20]);
    }

    #[test]
    fn times_before_a_new_start_of_the_computer_move_together() {
        // Twice the computer was started anew: before the 2, and before now.
        assert_eq!(straighten(&[900, 950, 2, 8], 5), [0, 0, 0, 5]);
        assert_eq!(
            straighten(&[900, 950, 200, 300], 1000),
            [150, 200, 200, 300]
        );
    }
}
