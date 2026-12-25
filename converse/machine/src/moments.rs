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
    /// Something was ordered between the moment at which the voice was asked to speak and the report
    /// of its first word. That report can be late, so nobody knows which of them is newer.
    SpeechOrOrder,
}

/// Something is read and has been heard.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HeardSpeech {
    /// The event with which the voice was asked to speak.
    pub(crate) asked_seq: u64,
    /// The one that reported that it does.
    pub(crate) heard_seq: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Meant {
    /// The orders that the assistant has not confirmed, the newest first.
    pub(crate) unconfirmed: Vec<Unconfirmed>,
    /// What is read now.
    pub(crate) speech: Option<HeardSpeech>,
    /// The newest thing that did not get through.
    pub(crate) failed: Option<Failed>,
}

impl Meant {
    /// "Never mind" means what is read now, unless something was ordered since.
    pub(crate) fn find_newest(&self) -> Option<Newest> {
        let order = self.unconfirmed.first().copied();
        let Some(speech) = self.speech else {
            return order.map(Newest::Order);
        };
        let heard_seq = speech.heard_seq;
        Some(match order {
            Some(order) if heard_seq < order.ordered_seq => Newest::Order(order),
            Some(order) if speech.asked_seq < order.ordered_seq => Newest::SpeechOrOrder,
            _ => Newest::Speech { heard_seq },
        })
    }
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

    /// Nobody is saying anything that could be about an earlier moment.
    pub(crate) fn forget_earlier(&mut self) {
        let last = self.changes.pop();
        self.changes.clear();
        self.changes.extend(last);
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
