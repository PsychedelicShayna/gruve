//! Turns the segment lines of the local dictation engines into GRUVE's events.

use gruve_events::{Event, Problem, SegId, Witness};
use serde::Deserialize;

/// A line that the engines print with `--segments=each`. No other line has all of these.
#[derive(Deserialize)]
struct Line {
    start_ms: u64,
    text: String,
    #[serde(rename = "final")]
    is_final: bool,
    failed: bool,
}

struct Known {
    start_ms: u64,
    rev: u32,
}

/// The segments of one recording so far.
pub struct Segments {
    first: SegId,
    known: Vec<Known>,
}

impl Segments {
    /// `first` is the number of the first segment. The others count on from it.
    pub fn starting_at(first: SegId) -> Self {
        Self {
            first,
            known: Vec::new(),
        }
    }

    /// The first number that is still free.
    pub fn next(&self) -> SegId {
        SegId(self.first.0 + self.known.len() as u64)
    }

    /// The event that a line of the engine stands for, if it is about a segment.
    pub fn event(&mut self, line: &str) -> Option<Event> {
        let line: Line = serde_json::from_str(line).ok()?;
        let same_start = |known: &Known| known.start_ms == line.start_ms;
        let index = self.known.iter().position(same_start).unwrap_or_else(|| {
            self.known.push(Known {
                start_ms: line.start_ms,
                rev: 0,
            });
            self.known.len() - 1
        });
        let known = &mut self.known[index];
        known.rev += 1;
        let seg = SegId(self.first.0 + index as u64);
        Some(if line.failed {
            Event::TextFailed {
                seg,
                problem: Problem::Recognition,
            }
        } else {
            Event::TextSegment {
                seg,
                rev: known.rev,
                text: line.text,
                last: line.is_final,
                witness: Witness::Unknown,
            }
        })
    }
}
