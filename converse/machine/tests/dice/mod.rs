//! Dice that always fall the same way, and a way to play many conversations with them.

use std::env;
use std::panic::{RefUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;

const CONVERSATIONS: u64 = 3_000;
const THREADS: u64 = 3;

pub struct Dice(u64);

impl Dice {
    /// The same number always gives the same conversation.
    pub fn new(number: u64) -> Dice {
        Dice(number.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn below(&mut self, end: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % end
    }

    pub fn one_in(&mut self, count: u64) -> bool {
        self.below(count) == 0
    }

    pub fn pick<T: Clone>(&mut self, choices: &[T]) -> T {
        choices[self.below(choices.len() as u64) as usize].clone()
    }

    #[allow(dead_code, reason = "not every test picks from what may be empty")]
    pub fn maybe_pick<T: Clone>(&mut self, choices: &[T]) -> Option<T> {
        (!choices.is_empty()).then(|| self.pick(choices))
    }
}

fn read_number(name: &str) -> Option<u64> {
    env::var(name).ok()?.parse().ok()
}

/// Plays the conversations with the numbers from 0 on, or the one that was asked for.
pub fn play_all(play: impl Fn(u64) + Sync + RefUnwindSafe) {
    if let Some(number) = read_number("CONVERSATION") {
        return play(number);
    }

    let count = read_number("CONVERSATIONS").unwrap_or(CONVERSATIONS);
    // One that breaks a rule does not hide the others.
    let broken = AtomicU64::new(0);
    thread::scope(|scope| {
        for part in 0..THREADS {
            let (broken, play) = (&broken, &play);
            scope.spawn(move || {
                for number in (part..count).step_by(THREADS as usize) {
                    if catch_unwind(|| play(number)).is_err() {
                        broken.fetch_add(1, Ordering::Relaxed);
                    }
                }
            });
        }
    });
    let broken = broken.into_inner();
    assert_eq!(broken, 0, "{broken} of {count} conversations break a rule");
}
