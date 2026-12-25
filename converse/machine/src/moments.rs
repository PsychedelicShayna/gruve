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

/// Something that "never mind" can mean.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Newest {
    Order(Unconfirmed),
    /// An order that the assistant or a worker is busy with.
    Sent,
    /// It keeps the event with which it was first heard when it goes on after a pause.
    Speech {
        heard_seq: u64,
    },
    /// The voice was asked to speak, and nobody has reported its first word yet, or something was
    /// ordered in between. That report can be late, so nobody knows which of them is newer.
    SpeechOrOrder,
}

/// Something is read, or will be in a moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Reading {
    /// The event with which the voice was asked to speak.
    pub(crate) asked_seq: u64,
    /// The one that reported that it does. Without one, nobody knows whether it can be heard yet.
    pub(crate) heard_seq: Option<u64>,
    /// The one with which it was paused. It cannot be heard since then.
    pub(crate) paused_seq: Option<u64>,
}

impl Reading {
    /// The order if it was given since the speech could be heard, or while that was paused. Otherwise
    /// nobody knows which of them is newer.
    fn compare(&self, ordered_seq: u64, order: Newest) -> Newest {
        let is_since = self.heard_seq.is_some_and(|it| it < ordered_seq);
        let was_silent = self.paused_seq.is_some_and(|it| it <= ordered_seq);
        match is_since || was_silent {
            true => order,
            false => Newest::SpeechOrOrder,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Meant {
    /// The orders that the assistant has not confirmed, the newest first.
    pub(crate) unconfirmed: Vec<Unconfirmed>,
    /// The event with which the newest of those was ordered that the assistant or a worker is busy
    /// with.
    pub(crate) sent_seq: Option<u64>,
    /// What is read now.
    pub(crate) speech: Option<Reading>,
    /// The newest thing that did not get through.
    pub(crate) failed: Option<Failed>,
    /// The assistant has asked something since then, so "send it" is an answer to that.
    pub(crate) is_answer: bool,
}

impl Meant {
    /// "Never mind" means what is read now, unless something was ordered since.
    pub(crate) fn find_newest(&self) -> Option<Newest> {
        let order = self.unconfirmed.first().copied();
        let Some(speech) = self.speech else {
            return order.map(Newest::Order);
        };
        // What the assistant has is often what the speech is about, so it has to be newer for certain
        // or perhaps.
        let sent = self.sent_seq.filter(|it| *it > speech.asked_seq);
        match order {
            Some(order) if speech.heard_seq.is_none() || order.ordered_seq > speech.asked_seq => {
                Some(speech.compare(order.ordered_seq, Newest::Order(order)))
            }
            _ => sent
                .map(|seq| speech.compare(seq, Newest::Sent))
                .or_else(|| {
                    let heard_seq = speech.heard_seq?;
                    Some(Newest::Speech { heard_seq })
                }),
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    const ASKED: u64 = 10;
    const HEARD: u64 = 20;
    const PAUSED: u64 = 30;

    fn describe(reading: Reading, unconfirmed: Option<u64>, sent_seq: Option<u64>) -> &'static str {
        let order = unconfirmed.map(|ordered_seq| Unconfirmed {
            utt: UttId(1),
            ordered_seq,
        });
        let meant = Meant {
            unconfirmed: order.into_iter().collect(),
            sent_seq,
            speech: Some(reading),
            ..Meant::default()
        };
        match meant.find_newest() {
            None => "nothing",
            Some(Newest::Order(_)) => "the order",
            Some(Newest::Sent) => "what goes on",
            Some(Newest::Speech { .. }) => "the speech",
            Some(Newest::SpeechOrOrder) => "unclear",
        }
    }

    /// The table in the README. Each row has the time of the newest order, and what "never mind" means
    /// if nobody has confirmed that order, and if somebody is busy with it.
    #[test]
    fn never_mind_during_a_speech_goes_by_the_table() {
        let speech = |heard_seq, paused_seq| Reading {
            asked_seq: ASKED,
            heard_seq,
            paused_seq,
        };
        let not_reported = speech(None, None);
        let heard = speech(Some(HEARD), None);
        let paused = speech(Some(HEARD), Some(PAUSED));
        let paused_early = speech(None, Some(PAUSED));

        let rows = [
            (heard, ASKED - 1, "the speech", "the speech"),
            (heard, ASKED + 1, "unclear", "unclear"),
            (heard, HEARD + 1, "the order", "what goes on"),
            (not_reported, ASKED - 1, "unclear", "nothing"),
            (not_reported, ASKED + 1, "unclear", "unclear"),
            (paused, ASKED - 1, "the speech", "the speech"),
            (paused, ASKED + 1, "unclear", "unclear"),
            (paused, HEARD + 1, "the order", "what goes on"),
            (paused, PAUSED + 1, "the order", "what goes on"),
            (paused_early, ASKED - 1, "unclear", "nothing"),
            (paused_early, ASKED + 1, "unclear", "unclear"),
            (paused_early, PAUSED + 1, "the order", "what goes on"),
        ];
        for (reading, ordered_seq, unconfirmed, sent) in rows {
            let case = format!("{reading:?}, ordered at {ordered_seq}");
            assert_eq!(
                describe(reading, Some(ordered_seq), None),
                unconfirmed,
                "{case}"
            );
            assert_eq!(describe(reading, None, Some(ordered_seq)), sent, "{case}");
        }
        assert_eq!(describe(heard, None, None), "the speech");
        assert_eq!(describe(not_reported, None, None), "nothing");
    }
}
