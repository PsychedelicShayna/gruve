//! Plays a stored stream without a clock.

use std::{collections::VecDeque, fs};

use gruve_events::Line;
use gruve_overlay::{Frame, View, frame};

pub const COLUMNS: usize = 64;
pub const SEED: u64 = 1;

pub struct Player {
    pub view: View,
    pub now: u64,
    lines: VecDeque<(u64, Line)>,
}

impl Player {
    pub fn open(name: &str) -> Player {
        let path = format!("{}/streams/{name}.jsonl", env!("CARGO_MANIFEST_DIR"));
        let text = fs::read_to_string(path).expect("the example stream exists");

        Player::over(text.lines().map(|line| {
            serde_json::from_str(line).expect("every line is in the format of the stream")
        }))
    }

    pub fn over(lines: impl IntoIterator<Item = Line>) -> Player {
        let mut now = 0;
        let lines: VecDeque<(u64, Line)> = lines
            .into_iter()
            .map(|line| {
                if let Line::Event(envelope) = &line {
                    now = envelope.mono_ms;
                }
                (now, line)
            })
            .collect();

        Player {
            view: View::new(COLUMNS),
            now: lines.front().map_or(0, |(time, _)| *time),
            lines,
        }
    }

    /// Moves the time on. False when the stream is over.
    pub fn advance(&mut self, ms: u64) -> bool {
        self.now += ms;
        while let Some((time, line)) = self.lines.pop_front_if(|(time, _)| *time <= self.now) {
            self.view.follow(&line, time);
        }
        self.view.pass_time(self.now);
        !self.lines.is_empty()
    }

    pub fn advance_to(&mut self, now: u64) {
        self.advance(now - self.now);
    }

    pub fn frame(&self) -> Frame {
        frame(&self.view, self.now, SEED)
    }
}

/// The letters as they stand in their rows.
pub fn rows(frame: &Frame) -> Vec<String> {
    let mut rows = vec![vec![' '; COLUMNS]; frame.panel.rows.ceil() as usize];
    for glyph in &frame.glyphs {
        let row = rows.get_mut(glyph.row.round().max(0.0) as usize);
        if let Some(cell) = row.and_then(|row| row.get_mut(glyph.column.round() as usize)) {
            *cell = glyph.letter;
        }
    }

    rows.into_iter()
        .map(|row| row.into_iter().collect::<String>().trim_end().to_owned())
        .collect()
}
