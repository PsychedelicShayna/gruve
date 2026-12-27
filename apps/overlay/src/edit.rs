//! A whole, replaceable dictation page. These updates stay on a private pipe.
//! Keeping them separate from conversation events prevents journal replay.

use std::io::{self, BufRead, Read};

use gruve_events::SegId;
use serde::Deserialize;

use crate::{
    Accent, Frame, GREEN, GREY, Glyph, Ink, Panel, ShownStatus, StatusLine, StreamClock, Tone,
    WHITE,
    matching::find_surviving_letters,
    motion::{Motion, eased, passed},
    unknown::{Unknown, next_drawing},
    wrap::wrap_words,
};

const YELLOW: [u8; 3] = [0xff, 0xd8, 0x83];
const RED: [u8; 3] = [0xff, 0x8b, 0x85];
const WIDE: usize = 104;
const COMPACT: usize = 76;
const ROWS: usize = 10;
const REVEAL: u64 = 270;
const REMOVE: u64 = 675;
const LIMIT: u64 = 524_288;

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Mark {
    /// Unicode scalar offset in the resulting draft, never a byte offset.
    start: usize,
    before: String,
    after: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    text: String,
    active: bool,
    mark: Option<Mark>,
    score: Option<f32>,
    complete: Option<f32>,
    #[serde(default)]
    label: String,
    #[serde(default)]
    preview: bool,
    #[serde(default)]
    pending: u8,
}

impl Draft {
    fn valid(&self) -> bool {
        self.text.chars().count() <= 48_000
            && self.label.len() <= 96
            && [self.score, self.complete]
                .into_iter()
                .flatten()
                .all(|p| (0.0..=1.0).contains(&p))
            && self.mark.as_ref().is_none_or(|m| {
                m.start <= self.text.chars().count()
                    && m.before.chars().count() <= 6000
                    && m.after.chars().count() <= 6100
                    && self
                        .text
                        .char_indices()
                        .map(|(i, _)| i)
                        .chain([self.text.len()])
                        .nth(m.start)
                        .is_some_and(|at| self.text[at..].starts_with(&m.after))
            })
    }

    fn status(&self, columns: usize) -> ShownStatus {
        let action = if !self.label.is_empty() && !matches!(self.label.as_str(), "Request" | "Word")
        {
            self.label.as_str()
        } else if !self.active {
            "Finished"
        } else if let Some(mark) = &self.mark {
            if mark.after.is_empty() {
                "Removed"
            } else {
                "Edited"
            }
        } else {
            "Listening"
        };
        let name = if self.preview {
            "Luna · Preview"
        } else {
            "Luna"
        };
        let tone = if self.mark.is_some() {
            Tone::Waiting
        } else {
            Tone::Listening
        };
        let mut line = StatusLine::new(tone, format!("{name}  /  {action}"));
        let mut hints = Vec::new();
        if let Some(score) = self.score {
            let what = match self.label.as_str() {
                "Request" | "Checking request" => "Request",
                "Word" | "Checking word" => "Word score",
                _ if self.complete.is_some() => "Request",
                _ => "Score",
            };
            hints.push(format!("{what} {:.0}%", score * 100.));
        }
        if let Some(complete) = self.complete {
            hints.push(format!("Complete {:.0}%", complete * 100.));
        }
        if !hints.is_empty() {
            line = line.with_hint(hints.join("   "));
        } else if self.mark.is_some() && self.active {
            line = line.with_hint("Luna, undo  ·  Luna, confirm");
        }
        ShownStatus {
            rows: line.rows(columns),
            line,
            opacity: 1.,
            time_left: None,
        }
    }
}

/// A single process receives one dictation. An EOF never starts another one.
pub fn follow_edits(
    mut input: impl BufRead,
    mut take: impl FnMut(Draft, StreamClock) -> bool,
) -> io::Result<()> {
    let clock = StreamClock::starting_at(0);
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        let n = input
            .by_ref()
            .take(LIMIT + 1)
            .read_until(b'\n', &mut bytes)?;
        if n == 0 {
            break;
        }
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "Invalid draft update");
        if n as u64 > LIMIT || bytes.last() != Some(&b'\n') {
            return Err(invalid());
        }
        let draft: Draft = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        if !draft.valid() {
            return Err(invalid());
        }
        let last = !draft.active;
        if !take(draft, clock) || last {
            break;
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug)]
struct Cell {
    index: usize,
    letter: char,
    column: f32,
    row: f32,
}

struct Page {
    rows: usize,
    cells: Vec<Cell>,
    gap: Option<usize>,
}

impl Page {
    // Wrap each paragraph separately so a generated list or drawing keeps
    // indentation and blank lines. Only visible cells reach the frame loop.
    fn new(text: &[char], columns: usize, focus: Option<usize>) -> Self {
        let mut cells = Vec::with_capacity(text.len());
        let mut row = 0;
        for paragraph in text.split(|c| *c == '\n') {
            if row > 0 {
                cells.push(row * columns); // one slot for the newline
            }
            let line = wrap_words(paragraph, row * columns, columns);
            row = (row + 1).max(line.end.div_ceil(columns));
            cells.extend(line.cells);
        }
        let total = row;
        let around = focus.map(|at| {
            cells
                .get(at)
                .map_or(total.saturating_sub(1), |i| i / columns)
        });
        let limit = if focus.is_some() { ROWS } else { 3 };
        let top = total.saturating_sub(limit);
        let split = around.filter(|&r| r < top).map(|r| r.saturating_sub(1));
        let mut shown = Vec::new();
        let gap = split.map(|_| ROWS - 4);
        for (index, (&letter, cell)) in text.iter().zip(cells).enumerate() {
            if letter == '\n' {
                continue;
            }
            let line = cell / columns;
            let row = match split {
                Some(start) if line >= start && line < start + ROWS - 4 => line - start,
                Some(_) if line >= total - 3 => ROWS - (total - line),
                None if line >= top => line - top,
                _ => continue,
            };
            let column = (cell % columns) as f32;
            shown.push(Cell {
                index,
                letter,
                column,
                row: row as f32,
            });
        }
        Self {
            rows: total.min(limit),
            cells: shown,
            gap,
        }
    }

    fn find(&self, index: usize) -> Option<Cell> {
        let i = self.cells.binary_search_by_key(&index, |c| c.index).ok()?;
        Some(self.cells[i])
    }
}

struct Transition {
    began: u64,
    old: Page,
    before: usize,
    after: usize,
    // Positions in the old spelling for matching characters in the new one.
    keep: Vec<Option<usize>>,
}

impl Transition {
    fn new(text: &[char], columns: usize, mark: &Mark, began: u64) -> Self {
        let before: Vec<char> = mark.before.chars().collect();
        let after: Vec<char> = mark.after.chars().collect();
        let mut old = text.to_vec();
        old.splice(mark.start..mark.start + after.len(), before.iter().copied());
        // Bound the quadratic word alignment. A long paragraph cross-fades.
        let keep = if before.len().max(after.len()) <= 160 {
            find_surviving_letters(&before, &after)
        } else {
            vec![None; after.len()]
        };
        Self {
            began,
            old: Page::new(&old, columns, Some(mark.start)),
            before: before.len(),
            after: after.len(),
            keep,
        }
    }
}

/// Presentation state for the native editing panel. No delivery or input path.
pub struct Editor {
    screen: usize,
    text: Vec<char>,
    page: Page,
    change: Option<Transition>,
    mark: Option<Mark>,
    heard: Vec<Option<u64>>,
    status: Option<ShownStatus>,
    width: Motion,
    height: Motion,
    pending: usize,
    end: Option<u64>,
    moving_until: u64,
}

impl Editor {
    pub fn new(columns: usize) -> Self {
        let screen = columns.clamp(4, WIDE);
        Self {
            screen,
            text: Vec::new(),
            page: Page::new(&[], screen, None),
            change: None,
            mark: None,
            heard: Vec::new(),
            status: None,
            width: Motion::resting(screen.min(COMPACT) as f32),
            height: Motion::resting(1.0),
            pending: 0,
            end: None,
            moving_until: 0,
        }
    }

    pub fn update(&mut self, update: Draft, now: u64) {
        let columns = if update.mark.is_some() {
            self.screen
        } else {
            self.screen.min(COMPACT)
        };
        let status = update.status(columns);
        let text: Vec<char> = update.text.chars().collect();
        let pending = if update.active {
            update.pending.min(24) as usize
        } else {
            0
        };
        let changed = self.mark != update.mark;
        if changed || text != self.text || pending != self.pending {
            let mut display = text.clone();
            if pending != 0 {
                if !display.is_empty() {
                    display.push(' ');
                }
                display.extend(std::iter::repeat_n('·', pending));
            }
            if text != self.text {
                // Match speech before applying this edit. New words may also
                // arrive at the other end of the page in this very frame.
                let mut speech = text.clone();
                let edit = update.mark.as_ref().filter(|_| changed);
                if let Some(m) = edit {
                    speech.splice(m.start..m.start + m.after.chars().count(), m.before.chars());
                }
                let prefix = self
                    .text
                    .iter()
                    .zip(&speech)
                    .take_while(|(l, r)| l == r)
                    .count();
                let suffix = self.text[prefix..]
                    .iter()
                    .rev()
                    .zip(speech[prefix..].iter().rev())
                    .take_while(|(l, r)| l == r)
                    .count();
                let count = speech.len() - prefix - suffix;
                self.heard.splice(
                    prefix..self.text.len() - suffix,
                    (0..count).map(|i| Some(now + (i as u64 * 12).min(275))),
                );
                if let Some(m) = edit {
                    self.heard.splice(
                        m.start..m.start + m.before.chars().count(),
                        m.after.chars().map(|_| None),
                    );
                }
            }
            self.text = text;
            self.page = Page::new(&display, columns, update.mark.as_ref().map(|m| m.start));
            let began = if changed {
                now
            } else {
                self.change.as_ref().map_or(now, |t| t.began)
            };
            if changed || now < began + REMOVE + REVEAL {
                self.change = update
                    .mark
                    .as_ref()
                    .map(|m| Transition::new(&display, columns, m, began));
            }
            self.mark = update.mark;
            self.pending = pending;
            self.width.go(now, columns as f32, now, REVEAL);
            let rows = self.page.rows as f32;
            if let Some(t) = &self.change
                && now < began + REMOVE + REVEAL / 2
                && t.after == 0
            {
                self.height
                    .go(now, (t.old.rows as f32).max(rows), now, REVEAL);
                self.height
                    .go(now, rows, began + REMOVE + REVEAL / 2, REVEAL / 2);
            } else {
                self.height.go(now, rows, now, REVEAL);
            }
            self.moving_until = now + 1050;
        }
        self.status = Some(status);
        if !update.active {
            self.end = Some(now + 1100);
        }
    }

    fn letters(&self, now: u64, glyphs: &mut Vec<Glyph>) {
        let (Some(mark), Some(change)) = (&self.mark, &self.change) else {
            return;
        };
        let removal = change.after == 0;
        let fade = if removal {
            passed(now, change.began + 390, 285)
        } else {
            passed(now, change.began, 190)
        };
        if fade >= 1. {
            return;
        }
        for c in &change.old.cells {
            if !(mark.start..mark.start + change.before).contains(&c.index) {
                continue;
            }
            let i = c.index - mark.start;
            if c.letter.is_whitespace()
                || (change.keep.len() <= 160 && change.keep.contains(&Some(i)))
            {
                continue;
            }
            let draw = passed(now, change.began, 275) * change.before as f32 - i as f32;
            glyphs.push(Glyph {
                letter: c.letter,
                column: c.column,
                row: c.row,
                ink: Ink {
                    color: if removal { RED } else { WHITE },
                    opacity: 1. - fade,
                },
                underline: if removal {
                    draw.clamp(0., 1.) * (1. - fade)
                } else {
                    0.
                },
                accent: Accent::Removal,
            });
        }
    }

    fn letter(&self, c: Cell, now: u64, seed: u64) -> Glyph {
        let mut g = Glyph {
            letter: if c.letter.is_control() { ' ' } else { c.letter },
            column: c.column,
            row: c.row,
            ink: Ink {
                color: WHITE,
                opacity: 1.,
            },
            underline: 0.,
            accent: Accent::Speech,
        };
        if c.index >= self.text.len() {
            if self.text.is_empty() || c.index > self.text.len() {
                g.letter = Unknown::new(seed, SegId(0), now).letter(c.index);
            }
            g.ink.color = GREY;
            return g;
        }
        if let Some(at) = self.heard[c.index] {
            let fade = passed(now, at, 540);
            g.ink.opacity = passed(now, at, 105);
            if fade < 0.48 {
                g.ink.color = GREEN;
            }
            g.underline = (1. - fade) * g.ink.opacity;
        }
        let (Some(mark), Some(t)) = (&self.mark, &self.change) else {
            return g;
        };
        if t.after == 0 {
            return g;
        }
        let Some(i) = c.index.checked_sub(mark.start) else {
            return g;
        };
        let old = if i < t.after {
            g.ink.color = YELLOW;
            g.accent = Accent::Change;
            g.underline = 0.93;
            if let Some(old) = t.keep[i] {
                old
            } else {
                let rise = eased(now, t.began + 55 + (i as u64 * 12).min(190), REVEAL);
                g.row += 0.32 * (1. - rise);
                g.ink.opacity = rise;
                g.underline *= rise;
                return g;
            }
        } else {
            i - t.after + t.before
        };
        let begins = t.began;
        if now < begins + REVEAL
            && let Some(from) = t.old.find(mark.start + old)
        {
            let progress = eased(now, begins, REVEAL);
            if from.row == c.row {
                g.column = from.column + (c.column - from.column) * progress;
            } else if progress < 0.5 {
                g.row = from.row;
                g.column = from.column;
                g.ink.opacity *= 1. - 2. * progress;
            } else {
                g.ink.opacity *= 2. * progress - 1.;
            }
        }
        g
    }

    pub fn frame(&self, now: u64, seed: u64) -> Frame {
        let mut glyphs = Vec::new();
        self.letters(now, &mut glyphs);
        // A deletion may move the *whole* viewport. Keep the strike and
        // every survivor on the same page, including the split divider.
        // Fade only cells that have to move, after the strike is gone.
        let deletion = self
            .mark
            .as_ref()
            .zip(self.change.as_ref())
            .filter(|(_, t)| t.after == 0 && now < t.began + REMOVE + REVEAL);
        let mut page = &self.page;
        let mut fade = 1.;
        let mut old = false;
        if let Some((_, t)) = deletion {
            let phase = passed(now, t.began + REMOVE, REVEAL);
            old = phase < 0.5;
            if old {
                page = &t.old;
            }
            fade = (phase * 2. - 1.).abs();
        }
        for &cell in &page.cells {
            let mut current = cell;
            let mut opacity = 1.;
            if let Some((m, t)) = deletion {
                let same = if old {
                    if current.index >= m.start {
                        if current.index < m.start + t.before {
                            continue;
                        }
                        current.index -= t.before;
                    }
                    self.page.find(current.index)
                } else {
                    let shift = if current.index < m.start { 0 } else { t.before };
                    t.old.find(current.index + shift)
                };
                if !same.is_some_and(|c| c.row == cell.row && c.column == cell.column) {
                    opacity = fade;
                }
            }
            let mut glyph = self.letter(current, now, seed);
            glyph.ink.opacity *= opacity;
            glyphs.push(glyph);
        }
        if let Some(row) = page.gap {
            for (i, letter) in "···".chars().enumerate() {
                glyphs.push(Glyph {
                    letter,
                    column: i as f32,
                    row: row as f32,
                    ink: Ink {
                        color: GREY,
                        opacity: 0.8,
                    },
                    underline: 0.,
                    accent: Accent::Speech,
                });
            }
        }
        let width = self.width.at(now);
        let height = self.height.at(now);
        glyphs.retain(|g| g.column + 0.5 <= width && g.row + 0.5 <= height);
        let status_rows = self.status.as_ref().map_or(0., |s| s.rows.len() as f32);
        let opacity = self.end.map_or(1., |end| 1. - passed(now, end - 180, 180));
        Frame {
            panel: Panel {
                columns: width,
                rows: height,
                status_rows,
                opacity,
            },
            glyphs,
            status: self.status.clone(),
            sound: None,
        }
    }

    pub fn next_change(&self, now: u64) -> Option<u64> {
        if self.end.is_some_and(|end| now >= end) {
            return None;
        }
        if now < self.moving_until || self.end.is_some() {
            return Some(now);
        }
        (self.pending > 0).then(|| next_drawing(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn draft(text: &str, mark: Option<(usize, &str, &str)>) -> Draft {
        let value = json!({
            "active":true,"text":text,
            "mark":mark.map(|(start,before,after)|json!({"start":start,"before":before,"after":after})),
        });
        let update: Draft = serde_json::from_value(value).unwrap();
        assert!(update.valid());
        update
    }

    #[test]
    fn old_edits_and_the_tail_share_the_wide_panel() {
        let mut view = Editor::new(120);
        let text = format!("A blue kite.\n{}now", "many intervening words\n".repeat(50));
        view.update(draft(&text, Some((2, "red", "blue"))), 0);
        let picture = view.frame(1800, 1);
        assert_eq!((picture.panel.rows, picture.panel.columns), (10., 104.));
        assert_eq!(
            picture
                .glyphs
                .iter()
                .filter(|g| g.accent == Accent::Change && g.underline > 0.)
                .map(|g| g.letter)
                .collect::<String>(),
            "blue"
        );
        assert_eq!(
            picture
                .glyphs
                .iter()
                .filter(|g| g.row == 9.)
                .map(|g| g.letter)
                .collect::<String>(),
            "now"
        );
        assert!(view.next_change(1800).is_none());
        view.update(draft(&text, None), 1800);
        let collapsed = view.frame(2400, 1);
        assert_eq!((collapsed.panel.rows, collapsed.panel.columns), (3., 76.));
        assert!(!collapsed.glyphs.iter().any(|g| g.accent == Accent::Change));
    }

    #[test]
    fn strike_fades_before_the_gap_closes_and_does_not_restart() {
        let mut view = Editor::new(90);
        let mark = Some((2, "blue ", ""));
        view.update(draft("A kite", mark), 0);
        let first = view.frame(320, 1);
        assert_eq!(
            first
                .glyphs
                .iter()
                .filter(|g| g.accent == Accent::Removal && g.underline > 0.)
                .map(|g| g.letter)
                .collect::<String>(),
            "blue"
        );
        assert_eq!(
            first
                .glyphs
                .iter()
                .find(|g| g.letter == 'k')
                .unwrap()
                .column,
            7.
        );
        view.update(draft("A kite again.", mark), 520);
        let fading = view.frame(545, 1);
        assert!(
            fading
                .glyphs
                .iter()
                .any(|g| g.accent == Accent::Removal && g.ink.opacity < 0.7)
        );
        let settled = view.frame(1300, 1);
        assert!(settled.glyphs.iter().all(|g| g.accent != Accent::Removal));
        assert_eq!(
            settled
                .glyphs
                .iter()
                .find(|g| g.letter == 'k')
                .unwrap()
                .column,
            2.
        );
    }

    #[test]
    fn only_changed_letters_rise_and_a_new_suffix_is_green() {
        let mut view = Editor::new(55);
        let mark = Some((2, "cart", "cast"));
        view.update(draft("é cast", mark), 10);
        let a = view.frame(35, 1);
        assert_eq!(
            a.glyphs
                .iter()
                .find(|g| g.letter == 'c')
                .unwrap()
                .ink
                .opacity,
            1.
        );
        assert!(
            a.glyphs
                .iter()
                .find(|g| g.letter == 's')
                .unwrap()
                .ink
                .opacity
                < 0.5
        );
        view.update(draft("é cast Z", mark), 820);
        let b = view.frame(980, 1);
        assert_eq!(b.panel.columns, 55.);
        let last = b.glyphs.iter().find(|g| g.letter == 'Z').unwrap();
        assert_eq!(last.ink.color, GREEN);
        assert!(last.underline > 0.);
    }

    #[test]
    fn multiline_and_blank_rows_survive() {
        let mut view = Editor::new(150);
        let lines = "\n\n /\\_/\\\n( o.o )\n > ^ <\n\n";
        view.update(draft(&format!("Hi.{lines}Back."), Some((3, "", lines))), 0);
        let frame = view.frame(1500, 1);
        assert_eq!(frame.panel.rows, 7.);
        let start = frame.glyphs.iter().find(|g| g.letter == '/').unwrap();
        assert_eq!((start.column, start.row), (1., 2.));
        assert_eq!(
            frame.glyphs.iter().find(|g| g.letter == 'B').unwrap().row,
            6.
        );
    }

    #[test]
    fn survivors_never_share_cells_with_a_multiline_strike() {
        for (rows, first, count) in [(10, 4, 1), (11, 4, 1), (11, 0, 1), (16, 3, 6), (36, 4, 12)] {
            let mut view = Editor::new(115);
            let lines: Vec<_> = (0..rows)
                .map(|i| format!("{}\n", (b'A' + i) as char))
                .collect();
            let original = lines.concat();
            let right = first + count;
            let edited = format!("{}{}", lines[..first].concat(), lines[right..].concat());
            view.update(draft(original.trim_end(), None), 0);
            view.update(
                draft(
                    edited.trim_end(),
                    Some((first * 2, &lines[first..right].concat(), "")),
                ),
                1500,
            );
            for at in (0..1200).step_by(7) {
                let mut occupied = std::collections::HashSet::new();
                for g in view.frame(1500 + at, 1).glyphs {
                    if !g.letter.is_whitespace() && g.ink.opacity > 0. {
                        assert!(
                            occupied.insert((g.row as usize, g.column as usize)),
                            "row {rows} at {at}"
                        );
                    }
                    if at == 350 && rows == 11 && first == 4 && g.letter == 'E' {
                        assert_eq!((g.row, g.accent), (3., Accent::Removal));
                    }
                }
            }
        }
    }

    #[test]
    fn stable_speech_keeps_its_age_across_revisions_and_edits() {
        let mut view = Editor::new(90);
        view.update(draft("a cat XM", None), 0);
        view.update(draft("the cat XM", None), 900);
        assert_eq!(view.frame(920, 1).glyphs.last().unwrap().ink.opacity, 1.);
        view.update(draft("the cat XM z", None), 1000);
        view.update(draft("the cot XM zr", Some((4, "cat", "cot"))), 1030);
        let frame = view.frame(1160, 1);
        for ch in ['z', 'r'] {
            let g = frame.glyphs.iter().find(|g| g.letter == ch).unwrap();
            assert_eq!(g.ink.color, GREEN);
            assert_eq!(g.ink.opacity, 1.);
        }
        assert_eq!(
            frame
                .glyphs
                .iter()
                .find(|g| g.letter == 'M')
                .unwrap()
                .ink
                .opacity,
            1.
        );
    }

    #[test]
    fn labels_and_completeness_have_independent_meanings() {
        for (label, score, complete, hint) in [
            ("Request", Some(0.94), None, "Request 94%"),
            ("Word", Some(0.52), None, "Word score 52%"),
            (
                "Word",
                Some(0.52),
                Some(0.26),
                "Word score 52%   Complete 26%",
            ),
            ("Request", None, Some(0.42), "Complete 42%"),
        ] {
            let line = format!(
                "{}\n",
                json!({"active":true,"text":"A kite","label":label,"score":score,"complete":complete})
            );
            follow_edits(line.as_bytes(), |d, _| {
                assert_eq!(d.status(104).line.hint.as_deref(), Some(hint));
                true
            })
            .unwrap();
        }
    }

    #[test]
    fn final_page_and_bounded_input() {
        let input = b"{\"text\":\"hi\",\"active\":false,\"score\":0.8,\"complete\":0.2}\ntrailing";
        let mut view = Editor::new(44);
        follow_edits(&input[..], |d, _| {
            view.update(d, 0);
            true
        })
        .unwrap();
        let frame = view.frame(600, 1);
        let hint = frame.status.unwrap().line.hint.unwrap();
        assert!(hint.contains("80%") && hint.contains("20%"));
        assert_eq!(view.frame(2100, 1).panel.opacity, 0.);
        assert_eq!(view.next_change(2100), None);
        for raw in [
            r#"{"text":"a","active":true,"score":1.1}"#,
            r#"{"text":"a","active":true,"mark":{"start":1,"before":"b","after":"a"}}"#,
            r#"{"text":"a","active":true,"unknown":1}"#,
        ] {
            assert!(follow_edits(format!("{raw}\n").as_bytes(), |_, _| panic!()).is_err());
        }
        assert!(follow_edits(&vec![b'x'; LIMIT as usize + 2][..], |_, _| panic!()).is_err());
    }
}
