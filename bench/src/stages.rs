//! Splits the wait between "stop" and the text into named stages.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::stand_in::{Connection, Log};

/// Where a moment of waiting goes. When several things happen at once the first in this order
/// takes it: recognition cannot be hurried, so time that overlaps it was not lost to anything else.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Stage {
    /// The provider is recognising speech.
    Recognising,
    /// TCP and TLS handshakes.
    Connecting,
    /// A request with audio is on its way.
    Uploading,
    /// The text is ready and nobody has asked for it.
    Unnoticed,
    /// Any other request, its answer, and the provider's work on it.
    Exchanging,
    /// From the key press until the microphone is closed.
    Stopping,
    /// Everything else on this machine: silence trimming, filters, handing over the text.
    Local,
}

impl Stage {
    pub const ALL: [Self; 7] = [Self::Recognising, Self::Connecting, Self::Uploading, Self::Unnoticed,
                                Self::Exchanging, Self::Stopping, Self::Local];

    pub fn name(self) -> &'static str {
        match self {
            Self::Recognising => "recognising",
            Self::Connecting => "connecting",
            Self::Uploading => "uploading",
            Self::Unnoticed => "unnoticed",
            Self::Exchanging => "exchanging",
            Self::Stopping => "stopping",
            Self::Local => "local",
        }
    }
}

type Span = (Stage, Instant, Instant);

/// When the client began to connect. `accept` returns after a trip and a half: SYN, SYN-ACK, ACK.
pub fn opened(connection: &Connection, rtt: Duration) -> Instant {
    connection.accepted - rtt - rtt / 2
}

/// The stand-in only sees arrivals. One way takes half a round trip, so the client's side of each
/// event is that much earlier or later.
fn spans(log: &Log, rtt: Duration) -> Vec<Span> {
    let half = rtt / 2;
    let mut spans = Vec::new();
    for c in &log.connections {
        spans.push((Stage::Connecting, opened(c, rtt), c.secured.unwrap_or(c.accepted) - half));
    }
    for r in &log.requests {
        if r.audio {
            spans.push((Stage::Uploading, r.first_byte - half, r.body_end));
        }
        spans.push((Stage::Exchanging, r.first_byte - half, r.replied + half));
    }
    for j in &log.jobs {
        spans.push((Stage::Recognising, j.created, j.done));
        if let Some(noticed) = j.noticed {
            spans.push((Stage::Unnoticed, j.done, noticed - half));
        }
    }
    spans
}

/// Milliseconds per stage. They add up to `end - stop`.
pub fn split(stop: Instant, closed: Instant, end: Instant, log: &Log, rtt: Duration) -> BTreeMap<String, f64> {
    let mut spans = spans(log, rtt);
    spans.push((Stage::Stopping, stop, closed));
    let mut edges: Vec<Instant> = spans.iter().flat_map(|s| [s.1, s.2]).chain([stop, end])
        .filter(|t| (stop..=end).contains(t)).collect();
    edges.sort();

    let mut totals: BTreeMap<String, f64> = Stage::ALL.iter().map(|s| (s.name().to_owned(), 0.0)).collect();
    for pair in edges.windows(2) {
        let stage = spans.iter().filter(|s| s.1 <= pair[0] && pair[1] <= s.2).map(|s| s.0).min().unwrap_or(Stage::Local);
        *totals.get_mut(stage.name()).unwrap() += (pair[1] - pair[0]).as_secs_f64() * 1000.0;
    }
    totals
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stand_in::{Job, Request};

    fn request(at: impl Fn(u64) -> Instant, times: [u64; 3], audio: bool) -> Request {
        Request { first_byte: at(times[0]), body_end: at(times[1]), replied: at(times[2]), bytes: 0, audio, text: None }
    }

    #[test]
    fn every_moment_is_counted_once() {
        let zero = Instant::now() + Duration::from_secs(10);
        let at = |ms| zero + Duration::from_millis(ms);
        // Round trip 100 ms. Connect 100..300, upload 300..500, job 500..900, noticed by a poll sent at 1000.
        let log = Log {
            connections: vec![Connection { accepted: at(250), secured: Some(at(350)) }],
            requests: vec![request(at, [350, 500, 500], true), request(at, [1050, 1050, 1050], false)],
            jobs: vec![Job { created: at(500), done: at(900), noticed: Some(at(1050)) }],
        };
        let totals = split(at(0), at(40), at(1200), &log, Duration::from_millis(100));
        let expect = [("stopping", 40.0), ("local", 160.0), ("connecting", 200.0), ("uploading", 200.0),
                      ("recognising", 400.0), ("unnoticed", 100.0), ("exchanging", 100.0)];
        for (name, ms) in expect {
            assert!((totals[name] - ms).abs() < 0.01, "{name}: {} instead of {ms}", totals[name]);
        }
        assert!((totals.values().sum::<f64>() - 1200.0).abs() < 0.01);
    }

    #[test]
    fn a_connection_opened_before_stop_costs_nothing_after_it() {
        let zero = Instant::now() + Duration::from_secs(10);
        let at = |ms| zero + Duration::from_millis(ms);
        let log = Log {
            connections: vec![Connection { accepted: at(150), secured: Some(at(250)) }],
            requests: vec![request(at, [1070, 1100, 1100], true)],
            jobs: vec![],
        };
        let totals = split(at(1000), at(1000), at(1150), &log, Duration::from_millis(100));
        assert_eq!(totals["connecting"], 0.0);
        assert!((totals["local"] - 20.0).abs() < 0.01);
        assert!((totals["uploading"] - 80.0).abs() < 0.01);
    }
}
