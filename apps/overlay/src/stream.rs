//! Reads the numbered stream, one JSON line each, from a file or a connection.
//!
//! Every line waits until its time has come. In a recording that keeps the original pace. On
//! a live connection a line arrives when its time has already come, so nothing waits.

use std::{
    io::{self, BufRead},
    thread,
    time::{Duration, Instant},
};

use gruve_events::Line;

/// The clock of the stream: which of its milliseconds is now.
#[derive(Clone, Copy, Debug)]
pub struct StreamClock {
    began: Instant,
    began_ms: u64,
}

impl StreamClock {
    fn starting_at(began_ms: u64) -> StreamClock {
        StreamClock {
            began: Instant::now(),
            began_ms,
        }
    }

    pub fn now_ms(self) -> u64 {
        self.began_ms + self.began.elapsed().as_millis() as u64
    }

    fn wait_until(self, ms: u64) {
        let due = self.began + Duration::from_millis(ms.saturating_sub(self.began_ms));
        thread::sleep(due.saturating_duration_since(Instant::now()));
    }
}

/// Hands over every line when its time has come, until the stream ends or `take` returns
/// false. The first event sets the clock.
pub fn follow(
    source: impl BufRead,
    mut take: impl FnMut(Line, StreamClock) -> bool,
) -> io::Result<()> {
    let mut clock = None;

    for line in source.lines() {
        let line: Line = serde_json::from_str(&line?)?;
        let clock = match &line {
            Line::Event(envelope) => {
                let clock =
                    *clock.get_or_insert_with(|| StreamClock::starting_at(envelope.mono_ms));
                clock.wait_until(envelope.mono_ms);
                clock
            }
            Line::Snapshot { .. } => clock.unwrap_or_else(|| StreamClock::starting_at(0)),
        };

        if !take(line, clock) {
            break;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recording_keeps_its_pace() {
        let event = |ms: u64| {
            format!(
                r#"{{"v":1,"seq":1,"mono_ms":{ms},"audio":0,"cause":null,"event":{{"type":"agent.up"}}}}"#
            )
        };
        let stream = [event(5000), event(5000), event(5060)].join("\n");
        let mut times = Vec::new();

        follow(stream.as_bytes(), |_, clock| {
            times.push(clock.now_ms());
            true
        })
        .expect("the stream is valid");

        assert!(times[1] < 5060 && times[2] >= 5060, "{times:?}");
    }

    #[test]
    fn a_broken_line_is_an_error() {
        assert!(follow(&b"{\"v\":1}\n"[..], |_, _| true).is_err());
    }
}
