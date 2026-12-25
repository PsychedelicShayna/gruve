//! What a command would have meant at an earlier moment.
//!
//! A spoken command is often understood seconds after it was said. Meanwhile an order can go out,
//! fail, or be dropped by hand. The command must not take the next best one then. So the machine
//! notes with every change what "never mind" and "try again" would mean from now on.

use gruve_events::UttId;

/// Something that "try again" can mean.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Failed {
    Order {
        utt: UttId,
        /// The event with which it failed. If it fails once more, that is another failure.
        since_seq: u64,
    },
    News {
        /// The event with which the assistant could not be told. Other news can fail later.
        since_seq: u64,
    },
}

impl Failed {
    pub(crate) fn since_seq(self) -> u64 {
        match self {
            Failed::Order { since_seq, .. } | Failed::News { since_seq } => since_seq,
        }
    }
}

/// An order that is sent again is another order, although it keeps its number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Unconfirmed {
    pub(crate) utt: UttId,
    /// The event with which it was ordered.
    pub(crate) ordered_seq: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Meant {
    /// The orders that the assistant has not confirmed, the newest first. "Never mind" means the
    /// first one.
    pub(crate) unconfirmed: Vec<Unconfirmed>,
    /// The newest thing that did not get through.
    pub(crate) failed: Option<Failed>,
    /// The assistant has asked something since then, so "send it" is an answer to that.
    pub(crate) is_answer: bool,
}

/// Nobody can tell which of several things was meant.
#[derive(Debug)]
pub(crate) struct Unclear;

#[derive(Debug, Default)]
pub(crate) struct Moments {
    /// With the event since which it was so.
    changes: Vec<(u64, Meant)>,
}

impl Moments {
    pub(crate) fn note(&mut self, seq: u64, meant: Meant) {
        if self.changes.last().is_none_or(|(_, last)| *last != meant) {
            self.changes.push((seq, meant));
        }
    }

    /// It turned out to be no order. It was a command or a noise, so nobody can have meant it.
    pub(crate) fn remove(&mut self, utt: UttId) {
        for (_, meant) in &mut self.changes {
            meant.unconfirmed.retain(|it| it.utt != utt);
        }
    }

    /// Nobody is saying anything that could be about an earlier moment. Only what was said between
    /// these events can still turn out to be a command.
    pub(crate) fn forget_earlier(&mut self, said: &[(u64, u64)]) {
        let ends = self.changes.iter().skip(1).map(|(since, _)| *since);
        let ends: Vec<_> = ends.collect();
        let mut place = 0;
        self.changes.retain(|(since, _)| {
            let end = ends.get(place).copied();
            place += 1;
            let is_in =
                |(first, last): &(u64, u64)| since <= last && end.is_some_and(|it| *first < it);
            end.is_none() || said.iter().any(is_in)
        });
    }

    /// What a command meant that began with one of these events or in between. An error if that
    /// changed meanwhile, even if it was the same again at the end.
    pub(crate) fn find_between<T: PartialEq>(
        &self,
        first: u64,
        last: u64,
        find: impl Fn(&Meant) -> T,
    ) -> Result<T, Unclear> {
        let before = self.changes.iter().rfind(|(since, _)| *since <= first);
        let meant = before.map_or_else(|| find(&Meant::default()), |(_, meant)| find(meant));
        let is_later = |since: &u64| (first + 1..=last).contains(since);
        let mut later = self.changes.iter().filter(|(since, _)| is_later(since));
        match later.all(|(_, it)| find(it) == meant) {
            true => Ok(meant),
            false => Err(Unclear),
        }
    }
}
