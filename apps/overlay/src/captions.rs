//! Speech is already paced by NeoPi. Do not synthesize random letters or
//! run dictation's correction animation over the words of a live call.
use crate::{Accent, Frame, Glyph, Ink, Panel, ShownStatus, StatusLine, WHITE, wrap::wrap_words};
use gruve_events::{LiveCaption, LiveSource};
use std::collections::VecDeque;

pub(crate) const ROWS: usize = 6;
const MAX_COLUMNS: usize = 82;

#[derive(Clone, Debug)]
pub(crate) struct Captions {
    columns: usize,
    turns: VecDeque<LiveCaption>,
}

impl Captions {
    pub fn new(columns: usize) -> Self {
        Self {
            columns: columns.min(MAX_COLUMNS),
            turns: VecDeque::new(),
        }
    }
    pub fn columns(&self) -> usize {
        self.columns
    }
    pub fn set_columns(&mut self, columns: usize) {
        self.columns = columns.min(MAX_COLUMNS);
    }
    pub fn is_empty(&self) -> bool {
        self.turns.is_empty()
    }
    pub fn clear(&mut self) {
        self.turns.clear()
    }

    pub fn put(&mut self, update: &LiveCaption) {
        let existing = self
            .turns
            .iter()
            .position(|v| v.source == update.source && v.turn == update.turn);
        if let Some(i) = existing {
            if self.turns[i].settled && !update.settled {
                return;
            }
            if update.text.is_empty() {
                self.turns.remove(i);
                return;
            }
        } else if update.text.is_empty() {
            return;
        }
        // Keep layout work proportional to the viewport even on a monologue.
        // Leave extra text before the top of the viewport for word wrap.
        let first = update
            .text
            .len()
            .saturating_sub((ROWS + 2) * MAX_COLUMNS * 4);
        let turn = LiveCaption {
            text: update.text[update.text.ceil_char_boundary(first)..].to_owned(),
            source: update.source,
            speaker: update.speaker.clone(),
            turn: update.turn,
            settled: update.settled,
        };
        if let Some(i) = existing {
            self.turns[i] = turn;
        } else {
            self.turns.push_back(turn);
            if self.turns.len() > ROWS {
                self.turns.pop_front();
            }
        }
    }

    pub fn frame(&self, status: StatusLine) -> Option<Frame> {
        let width = self.columns;
        let indent = if width >= 24 { 9 } else { 0 };
        let measure = width - indent;
        let mut lines = VecDeque::new();
        for turn in self.turns.iter().rev() {
            let words: Vec<char> = turn
                .text
                .chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect();
            let wrapped = wrap_words(&words, 0, measure);
            let count = wrapped.end.div_ceil(measure).max(1);
            let visible = count.min(ROWS - lines.len());
            let offset = count - visible;
            let mut shown = vec![Vec::new(); visible];
            for (cell, c) in wrapped.cells.into_iter().zip(words) {
                if c != ' ' && cell / measure >= offset {
                    shown[cell / measure - offset].push((cell % measure, c));
                }
            }
            for (i, letters) in shown.into_iter().enumerate().rev() {
                lines.push_front((turn, i == 0, i + 1 == visible, letters));
            }
            if lines.len() >= ROWS {
                break;
            }
        }
        if lines.is_empty() {
            return None;
        }
        let mut glyphs = Vec::with_capacity(lines.len() * width);
        let mut put = |row: usize, column: usize, letter, color, opacity| {
            glyphs.push(Glyph {
                letter,
                row: row as f32,
                column: column as f32,
                ink: Ink { color, opacity },
                underline: 0.0,
                accent: Accent::Speech,
            });
        };
        for (row, (turn, first, last, letters)) in lines.iter().enumerate() {
            let color = match turn.source {
                LiveSource::User => [111, 229, 193],
                LiveSource::Assistant => [149, 190, 255],
                LiveSource::Backend => [210, 171, 255],
            };
            if *first && indent > 0 {
                for (x, c) in turn
                    .speaker
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(indent - 2)
                    .enumerate()
                {
                    put(row, x, c, color, 1.0);
                }
            }
            for &(x, c) in letters {
                put(
                    row,
                    indent + x,
                    c,
                    if indent == 0 { color } else { WHITE },
                    if turn.settled { 0.91 } else { 1.0 },
                );
            }
            if *last && !turn.settled {
                let end = letters.last().map_or(0, |(x, _)| x + 1);
                if end < measure {
                    put(row, indent + end, '▏', color, 1.0);
                }
            }
        }
        let rows = status.rows(width);
        Some(Frame {
            panel: Panel {
                columns: width as f32,
                rows: lines.len() as f32,
                status_rows: rows.len().max(1) as f32,
                opacity: 1.0,
            },
            glyphs,
            status: Some(ShownStatus {
                line: status,
                rows,
                opacity: 1.0,
                time_left: None,
            }),
            sound: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Tone;

    fn render(c: &Captions) -> Frame {
        c.frame(StatusLine::new(Tone::Listening, "Listening"))
            .unwrap()
    }

    #[test]
    fn first_partial_has_text_and_a_cursor_and_final_replaces_it_without_waiting() {
        let mut captions = Captions::new(72);
        let mut turn = LiveCaption {
            source: LiveSource::User,
            turn: 1,
            speaker: "You".into(),
            text: "Sta".into(),
            settled: false,
        };
        captions.put(&turn);
        let text = |f: Frame| f.glyphs.iter().map(|g| g.letter).collect::<String>();
        assert_eq!(text(render(&captions)), "YouSta▏");
        turn.text = "Stop.".into();
        turn.settled = true;
        captions.put(&turn);
        assert_eq!(text(render(&captions)), "YouStop.");
        captions.clear();
        assert!(captions.is_empty());
    }

    #[test]
    fn long_drafts_show_the_spoken_end_and_speaker_even_on_narrow_screens() {
        for cols in [4, 18, 24, 64, 148] {
            let mut captions = Captions::new(cols);
            captions.put(&LiveCaption {
                source: LiveSource::Backend,
                turn: 3,
                speaker: "Epsilon".into(),
                text: format!("{} End", "Nächte und Grüße. ".repeat(1400)),
                settled: true,
            });
            let frame = render(&captions);
            assert_eq!(frame.panel.rows, ROWS as f32);
            assert!(
                frame
                    .glyphs
                    .iter()
                    .all(|g| g.column < frame.panel.columns && g.row < frame.panel.rows)
            );
            let shown = frame.glyphs.iter().map(|g| g.letter).collect::<String>();
            if cols >= 24 {
                assert!(shown.starts_with("Epsilon"));
            }
            assert!(shown.ends_with("End"));
        }
    }
}
