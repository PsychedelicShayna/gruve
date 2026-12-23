//! Numbers that move smoothly to a new value instead of jumping there.

/// How long something takes to move aside.
pub const GLIDE_MS: u64 = 260;

/// How much of a movement is done, from 0 to 1. Fast at first, then slower.
pub fn eased(now: u64, begins: u64, lasts: u64) -> f32 {
    if now >= begins + lasts {
        return 1.0;
    }

    let left = 1.0 - now.saturating_sub(begins) as f32 / lasts as f32;
    1.0 - left * left * left
}

/// The part of a time span that has passed, from 0 to 1, at an even pace.
pub fn passed(now: u64, begins: u64, lasts: u64) -> f32 {
    (now.saturating_sub(begins) as f32 / lasts as f32).min(1.0)
}

#[derive(Clone, Debug, PartialEq)]
struct Move {
    begins: u64,
    lasts: u64,
    from: f32,
    to: f32,
}

/// A number and its planned movements, in the order of time.
#[derive(Clone, Debug, PartialEq)]
pub struct Motion {
    moves: Vec<Move>,
}

impl Motion {
    pub fn resting(value: f32) -> Motion {
        let rest = Move {
            begins: 0,
            lasts: 0,
            from: value,
            to: value,
        };

        Motion { moves: vec![rest] }
    }

    fn move_at(&self, now: u64) -> &Move {
        self.moves
            .iter()
            .rev()
            .find(|planned| planned.begins <= now)
            .unwrap_or(&self.moves[0])
    }

    pub fn at(&self, now: u64) -> f32 {
        let current = self.move_at(now);
        let done = eased(now, current.begins, current.lasts);
        current.from + (current.to - current.from) * done
    }

    /// Where it will be when all planned movements are over.
    pub fn target(&self) -> f32 {
        self.moves[self.moves.len() - 1].to
    }

    /// The same number after all planned movements.
    pub fn finished(&self) -> Motion {
        Motion::resting(self.target())
    }

    /// Plans a movement. Whatever was planned for later is forgotten.
    pub fn go(&mut self, to: f32, begins: u64, lasts: u64) {
        while self.moves.len() > 1 && self.moves[self.moves.len() - 1].begins >= begins {
            self.moves.pop();
        }

        if self.target() == to {
            return;
        }

        let from = self.at(begins);
        self.moves.push(Move {
            begins,
            lasts,
            from,
            to,
        });

        // Two are enough: the newest, and what is seen until it begins. Plans reach further.
        let still_needed = self
            .moves
            .iter()
            .rposition(|planned| planned.begins + planned.lasts < begins)
            .unwrap_or(0);
        self.moves.drain(..still_needed);
    }

    /// When the value changes next: `now` while it moves, `None` if it rests for good.
    pub fn next_change(&self, now: u64) -> Option<u64> {
        let current = self.move_at(now);
        if now < current.begins + current.lasts {
            return Some(now);
        }

        self.moves
            .iter()
            .map(|planned| planned.begins)
            .find(|begins| *begins > now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_goal_starts_from_where_the_number_is() {
        let mut width = Motion::resting(10.0);
        width.go(20.0, 1000, 200);
        let midway = width.at(1100);
        width.go(0.0, 1100, 200);

        assert_eq!(width.at(1100), midway);
        assert_eq!(width.at(1300), 0.0);
    }

    #[test]
    fn later_plans_wait_and_can_be_replaced() {
        let mut opacity = Motion::resting(1.0);
        opacity.go(0.0, 5000, 100);
        assert_eq!(opacity.at(4999), 1.0);
        assert_eq!(opacity.next_change(1000), Some(5000));

        opacity.go(1.0, 2000, 100);
        assert_eq!(opacity.at(6000), 1.0);
        assert_eq!(opacity.next_change(1000), None);
    }
}
