//! The numbered stream of events that everyone follows.

use std::collections::VecDeque;

use gruve_events::{Envelope, Event, VERSION};
use tokio::sync::broadcast;

use crate::timers::Moment;

/// How far a subscriber may fall behind before it gets a new snapshot instead.
const EVENTS_KEPT: usize = 256;

pub struct Stream {
    last_seq: u64,
    recent: VecDeque<Envelope>,
    live: broadcast::Sender<Envelope>,
    /// Only displays that explicitly asked for this call's words.
    panels: broadcast::Sender<Envelope>,
}

impl Stream {
    /// Goes on behind the events that the journal has.
    pub fn new(last_seq: u64) -> Stream {
        Stream {
            last_seq,
            recent: VecDeque::with_capacity(EVENTS_KEPT),
            live: broadcast::Sender::new(EVENTS_KEPT),
            panels: broadcast::Sender::new(EVENTS_KEPT),
        }
    }

    pub fn last_seq(&self) -> u64 {
        self.last_seq
    }

    /// Gives an event its place.
    pub fn number(&mut self, event: Event, cause: Option<u64>, now: Moment) -> Envelope {
        self.last_seq += 1;
        Envelope {
            v: VERSION,
            seq: self.last_seq,
            mono_ms: now.mono_ms,
            audio: now.sample,
            cause,
            event,
        }
    }

    pub fn publish(&mut self, envelope: &Envelope) {
        if self.panels.receiver_count() != 0 {
            let _ = self.panels.send(envelope.clone());
        }
        // No replay, ordinary event feed or missed-event recovery for call text.
        if matches!(envelope.event, Event::LiveCaption { .. }) {
            return;
        }
        // Show a held sequence to current subscribers only. A later request
        // for missed events must not recover a cancelled or corrected draft.
        if matches!(envelope.event, Event::OrderDraft { .. }) {
            let _ = self.live.send(envelope.clone());
            return;
        }
        if self.recent.len() == EVENTS_KEPT {
            self.recent.pop_front();
        }
        self.recent.push_back(envelope.clone());
        // An error only means that nobody follows right now.
        let _ = self.live.send(envelope.clone());
    }

    /// Everything after that number, or nothing if some of it is no longer known.
    pub fn find_missed(&self, after: u64) -> Vec<Envelope> {
        let is_complete = self
            .recent
            .front()
            .is_some_and(|oldest| oldest.seq <= after.saturating_add(1));
        if !is_complete {
            return Vec::new();
        }
        self.recent
            .iter()
            .filter(|envelope| envelope.seq > after)
            .cloned()
            .collect()
    }

    pub fn follow(&self, preview: bool) -> broadcast::Receiver<Envelope> {
        if preview {
            self.panels.subscribe()
        } else {
            self.live.subscribe()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_caption_in_a_normal_subscription_or_replay() {
        let mut stream = Stream::new(0);
        let mut display = stream.follow(true);
        let mut normal = stream.follow(false);
        let transient = stream.number(
            Event::LiveCaption { caption: None },
            None,
            Moment {
                mono_ms: 1,
                sample: 0,
            },
        );
        stream.publish(&transient);
        assert_eq!(display.try_recv().unwrap(), transient);
        assert!(normal.try_recv().is_err());
        assert!(stream.find_missed(0).is_empty());
        let status = stream.number(
            Event::LiveAudio { indicator: None },
            None,
            Moment {
                mono_ms: 2,
                sample: 0,
            },
        );
        stream.publish(&status);
        assert_eq!(normal.try_recv().unwrap(), status);
        assert_eq!(display.try_recv().unwrap(), status);
        assert_eq!(stream.find_missed(1), [status]);
    }
}
