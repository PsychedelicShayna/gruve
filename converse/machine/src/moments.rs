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
    News,
}

/// An order that is sent again is another order, although it keeps its number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Unconfirmed {
    pub(crate) utt: UttId,
    /// The event with which it was ordered.
    pub(crate) ordered_seq: u64,
}

/// Something that "never mind" can mean.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Newest {
    Order(Unconfirmed),
    /// It keeps the event with which it was first heard when it goes on after a pause.
    Speech {
        heard_seq: u64,
    },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Meant {
    /// The orders that the assistant has not confirmed, the newest first.
    pub(crate) unconfirmed: Vec<Unconfirmed>,
    /// The event with which the speech was first heard that is read now.
    pub(crate) heard_seq: Option<u64>,
    /// The newest thing that did not get through.
    pub(crate) failed: Option<Failed>,
}

impl Meant {
    /// "Never mind" means what is read now, unless something was ordered since.
    pub(crate) fn find_newest(&self) -> Option<Newest> {
        let order = self.unconfirmed.first().copied();
        let is_later = |heard_seq: &u64| order.is_none_or(|it| it.ordered_seq <= *heard_seq);
        let speech = self.heard_seq.filter(is_later);
        speech
            .map(|heard_seq| Newest::Speech { heard_seq })
            .or(order.map(Newest::Order))
    }
}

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

    /// Nobody is saying anything that could be about an earlier moment.
    pub(crate) fn forget_earlier(&mut self) {
        let last = self.changes.pop();
        self.changes.clear();
        self.changes.extend(last);
    }

    /// How it was after this event.
    pub(crate) fn find(&self, seq: u64) -> Meant {
        let known = self.changes.iter().rfind(|(since, _)| *since <= seq);
        known.map_or_else(Meant::default, |(_, meant)| meant.clone())
    }
}
