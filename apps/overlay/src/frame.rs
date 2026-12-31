//! The picture of one moment.

use std::ops::Range;

use crate::{
    line::{
        APPEARING_MS, Arrival, LEAVING_MS, Letter, Line, Piece, SETTLED_MS, UNDERLINE_FADES_MS,
        VISIBLE_ROWS,
    },
    motion::passed,
    status::{StatusLine, StatusRow, part_columns},
    unknown::Unknown,
    view::{STATUS_FADES_MS, View},
    wrap::{Place, cell_at, place_after},
};

pub const GREY: [u8; 3] = [0x8a, 0x8f, 0x98];
pub const GREEN: [u8; 3] = [0x4c, 0xc3, 0x8a];
pub const WHITE: [u8; 3] = [0xec, 0xee, 0xf2];

/// A colour, and how much it covers what is behind it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ink {
    pub color: [u8; 3],
    pub opacity: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accent {
    Speech,
    Change,
    Removal,
}

/// One letter. Column and row count from the top left of the panel; they are fractions while
/// the letter moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glyph {
    pub letter: char,
    pub column: f32,
    pub row: f32,
    pub ink: Ink,
    /// Visibility of the underline, or strike for a deletion.
    pub underline: f32,
    pub accent: Accent,
}

/// What everything stands on, measured in letters and rows of text. The rows of the status
/// line need room below.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Panel {
    pub columns: f32,
    pub rows: f32,
    pub status_rows: f32,
    pub opacity: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShownStatus {
    pub line: StatusLine,
    pub rows: Vec<StatusRow>,
    pub opacity: f32,
    /// How much of a short period for an answer is left, from 1 to 0.
    pub time_left: Option<f32>,
}

/// What the sound that was just heard means.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShownSound {
    pub name: &'static str,
    pub opacity: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub panel: Panel,
    pub glyphs: Vec<Glyph>,
    pub status: Option<ShownStatus>,
    pub sound: Option<ShownSound>,
}

fn blended(from: [u8; 3], to: [u8; 3], share: f32) -> [u8; 3] {
    std::array::from_fn(|part| {
        let (from, to) = (f32::from(from[part]), f32::from(to[part]));
        (from + (to - from) * share).round() as u8
    })
}

/// Collects the letters of a line that are inside the panel.
struct Drawing<'line> {
    line: &'line Line,
    now: u64,
    top: f32,
    opacity: f32,
    glyphs: Vec<Glyph>,
}

impl Drawing<'_> {
    fn put(&mut self, letter: char, place: Place, ink: Ink, underline: f32) {
        let row = place.row as f32 - self.top;
        let last_row = VISIBLE_ROWS as f32 - 1.0;
        // Rows that leave or enter fade at the edge.
        let inside = (1.0 + row).min(1.0 + last_row - row).clamp(0.0, 1.0);
        let opacity = ink.opacity * inside * self.opacity;
        let is_visible = opacity > 0.0 && (letter != ' ' || underline > 0.0);

        if is_visible && place.column < self.line.columns as f32 {
            self.glyphs.push(Glyph {
                letter,
                column: place.column,
                row,
                ink: Ink { opacity, ..ink },
                underline: underline * inside * self.opacity,
                accent: Accent::Speech,
            });
        }
    }

    /// Draws unknown letters from one cell up to another. The last one appears gradually.
    fn put_unknown(
        &mut self,
        unknown: Unknown,
        first: usize,
        cells: (f32, f32),
        room: &Range<f32>,
        opacity: f32,
    ) {
        let (begin, end) = cells;
        let count = (end - begin).max(0.0).ceil() as usize;

        for index in 0..count {
            let cell = begin + index as f32;
            if !room.contains(&cell) {
                continue;
            }
            let ink = Ink {
                color: GREY,
                opacity: (end - cell).min(1.0) * opacity,
            };
            let place = place_after(cell, self.line.columns);
            // A space at the start of a row would look like an indent.
            let letter = if place.column < 1.0 {
                unknown.mark(first + index)
            } else {
                unknown.letter(first + index)
            };
            self.put(letter, place, ink, 0.0);
        }
    }

    fn put_known(&mut self, letter: &Letter) {
        let (place, visible) = letter.standing(self.now);
        let (color, opacity, underline) = match letter.arrival {
            Arrival::Settles { at, underlined } => {
                let settled = passed(self.now, at, SETTLED_MS);
                let underline = if self.now < underlined {
                    0.0
                } else {
                    1.0 - passed(self.now, underlined, UNDERLINE_FADES_MS)
                };
                (blended(GREEN, WHITE, settled), 1.0, underline)
            }
            Arrival::Appears { at } => (WHITE, passed(self.now, at, APPEARING_MS), 0.0),
        };

        let ink = Ink {
            color,
            opacity: opacity * visible,
        };
        self.put(letter.letter, place, ink, underline * visible);
    }

    fn put_piece(&mut self, piece: &Piece, begin: f32, seed: u64) {
        let unknown = Unknown::new(seed, piece.seg, self.now);
        let (begin, end) = piece.unknown_cells(begin, self.now);
        let room = if piece.has_unknown_letters(self.now) {
            self.line.room_for_unknown(piece, self.now)
        } else {
            0.0..f32::MAX
        };

        if piece.letters.is_empty() {
            self.put_unknown(unknown, 0, (begin, end), &room, piece.unfaded(self.now));
            return;
        }

        let columns = self.line.columns;
        let cell_of = |letter: &Letter| cell_at(letter.place, columns);
        let first_unknown = piece.first_unknown(self.now);
        let is_revealing = self.now >= piece.reveal_begins;
        let mut free = begin;

        for (index, letter) in piece.letters.iter().enumerate() {
            // The underline ends with the last word of a row, not with the space after it.
            let next_row = piece.letters.get(index + 1).map(|next| next.place.row);
            if letter.letter == ' ' && next_row != Some(letter.place.row) {
                continue;
            }

            if letter.is_known(self.now) {
                self.put_known(letter);
            } else if is_revealing {
                let (place, visible) = letter.standing(self.now);
                let ink = Ink {
                    color: GREY,
                    opacity: (end - cell_of(letter)).clamp(0.0, 1.0) * visible,
                };
                if room.contains(&cell_at(place, columns)) {
                    self.put(unknown.letter(index), place, ink, 0.0);
                }
            }

            if is_revealing || index < first_unknown {
                free = cell_of(letter) + 1.0;
            }
        }

        if !piece.has_unknown_letters(self.now) {
            return;
        }

        // Before its turn, a piece with a text still looks as if it had none.
        let (first, begin) = if is_revealing {
            // What comes after the words is a new word. At the start of a row it needs no space.
            let is_row_start = place_after(free, columns).column < 1.0;
            let space = if is_row_start { 0.0 } else { 1.0 };
            (piece.letters.len() + 1, free + space)
        } else {
            (first_unknown, free)
        };
        self.put_unknown(unknown, first, (begin, end), &room, 1.0);
    }

    fn put_leaving(&mut self) {
        for gone in &self.line.leaving {
            let ink = Ink {
                color: WHITE,
                opacity: 1.0 - passed(self.now, gone.since, LEAVING_MS),
            };
            self.put(gone.letter, gone.place, ink, 0.0);
        }
    }
}

/// How visible something is that needs more columns or rows than the panel has.
fn visible_without(missing: f32) -> f32 {
    1.0 - (2.0 * missing).clamp(0.0, 1.0)
}

fn draw_status(view: &View, now: u64) -> Option<ShownStatus> {
    let (before, present) = view.status_at(now);

    // The line before goes first, as far as it had come. Then the present one comes.
    let (status, opacity) = if now < present.appears {
        let before = before?;
        let goes = passed(now, present.begins, STATUS_FADES_MS);
        let reached = before.opacity_at(present.begins);
        (before.line.as_ref()?, reached * (1.0 - goes))
    } else {
        (present.line.as_ref()?, present.opacity_at(now))
    };
    let time_left = status.closes.map(|(begins, ends)| {
        let lasts = ends.saturating_sub(begins).max(1);
        1.0 - passed(now, begins, lasts)
    });

    // It appears together with its room, and never outside the panel.
    let rows = status.rows(view.line.columns);
    let widest = rows.iter().map(StatusRow::columns).fold(0.0, f32::max);
    let missing_columns = widest - view.columns.at(now);
    let missing_rows = rows.len() as f32 - view.status_rows.at(now);
    let room = visible_without(missing_columns.max(missing_rows));

    Some(ShownStatus {
        line: status.clone(),
        rows,
        opacity: opacity.min(room),
        time_left,
    })
}

fn draw_sound(view: &View, now: u64) -> Option<ShownSound> {
    let sound = view.sound.filter(|sound| now < sound.until)?;
    let comes = passed(now, sound.since, STATUS_FADES_MS);
    let goes = passed(now, sound.until - STATUS_FADES_MS, STATUS_FADES_MS);

    // Beside a status line it needs room. The panel may still be growing, or be full.
    let (before, present) = view.status_at(now);
    let going = before.filter(|_| now < present.appears);
    let status = going
        .into_iter()
        .chain([present])
        .filter_map(|status| status.line.as_ref())
        .filter_map(|status| status.rows(view.line.columns).pop())
        .map(|last| last.columns())
        .fold(0.0, f32::max);
    let needed = part_columns(sound.name) + status;
    let room = visible_without(needed - view.columns.at(now));

    Some(ShownSound {
        name: sound.name,
        opacity: comes.min(1.0 - goes).min(room),
    })
}

/// Draws one moment. The same input always gives the same picture. `seed` chooses the letters
/// of speech that is not recognised yet.
pub fn frame(view: &View, now_ms: u64, seed: u64) -> Frame {
    if let Some(preview) = view.live_frame(now_ms) {
        return preview;
    }
    let mut drawing = Drawing {
        line: &view.line,
        now: now_ms,
        top: view.line.top.at(now_ms),
        opacity: view.text_opacity.at(now_ms),
        glyphs: Vec::new(),
    };

    if drawing.opacity > 0.0 {
        drawing.put_leaving();
        for (piece, begin) in view.line.pieces_with_begin(now_ms) {
            drawing.put_piece(piece, begin, seed);
        }
    }

    Frame {
        panel: Panel {
            columns: view.columns.at(now_ms),
            rows: view.line.rows.at(now_ms) * view.text_room.at(now_ms),
            status_rows: view.status_rows.at(now_ms),
            opacity: view.opacity.at(now_ms),
        },
        glyphs: drawing.glyphs,
        status: draw_status(view, now_ms),
        sound: draw_sound(view, now_ms),
    }
}
