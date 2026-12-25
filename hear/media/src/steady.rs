//! Turns streams that come and go into a steady answer.

use std::time::{Duration, Instant};

/// Players often close one stream and open the next between two songs. A pause this short does
/// not count as silence. It also covers the rest that is still on its way to the speaker.
const SILENCE: Duration = Duration::from_millis(500);

/// Sound counts from its first moment, silence only after a while.
#[derive(Default)]
pub struct Steady {
    told: Option<bool>,
    quiet_since: Option<Instant>,
}

impl Steady {
    /// Returns the new answer if it has changed. The first one always counts as a change.
    pub fn update(&mut self, is_playing: bool, now: Instant) -> Option<bool> {
        if is_playing {
            self.quiet_since = None;
        } else {
            let since = *self.quiet_since.get_or_insert(now);
            if now < since + SILENCE {
                return None;
            }
        }

        let is_news = self.told != Some(is_playing);
        self.told = Some(is_playing);
        is_news.then_some(is_playing)
    }

    /// When to look again, even if nothing happens until then.
    pub fn next_look(&self) -> Option<Instant> {
        let since = self.quiet_since.filter(|_| self.told != Some(false))?;
        Some(since + SILENCE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOMENT: Duration = Duration::from_millis(100);

    #[test]
    fn sound_counts_at_once_and_silence_after_a_while() {
        let start = Instant::now();
        let mut steady = Steady::default();

        assert_eq!(steady.update(true, start), Some(true));
        assert_eq!(steady.update(true, start + MOMENT), None);
        assert_eq!(steady.next_look(), None);

        let end = start + 2 * MOMENT;
        assert_eq!(steady.update(false, end), None);
        assert_eq!(steady.next_look(), Some(end + SILENCE));
        assert_eq!(steady.update(false, end + SILENCE), Some(false));
        assert_eq!(steady.next_look(), None);
    }

    #[test]
    fn a_gap_between_two_songs_is_not_silence() {
        let start = Instant::now();
        let mut steady = Steady::default();

        steady.update(true, start);
        assert_eq!(steady.update(false, start + MOMENT), None);
        assert_eq!(steady.update(true, start + 2 * MOMENT), None);
        assert_eq!(steady.update(false, start + 2 * SILENCE), None);
    }

    #[test]
    fn silence_at_the_start_is_told_too() {
        let start = Instant::now();
        let mut steady = Steady::default();

        assert_eq!(steady.update(false, start), None);
        assert_eq!(steady.update(false, start + SILENCE), Some(false));
        assert_eq!(steady.update(false, start + 2 * SILENCE), None);
    }
}
