//! Paints a frame: the panel, the letters with their underline, and the status line.

use ab_glyph::FontArc;

use crate::{
    Accent, Frame, GREEN, GREY, Ink, Panel, ShownSound, ShownStatus, Tone, WHITE,
    lettering::Lettering,
    picture::{Picture, premultiplied},
    status::{STATUS_SIZE, part_columns},
};

const DARK: [u8; 3] = [0x14, 0x16, 0x1b];
const AMBER: [u8; 3] = [0xe5, 0xb1, 0x4f];
const RED: [u8; 3] = [0xe5, 0x66, 0x5c];

const PANEL_OPACITY: f32 = 0.95;
const EDGE_OPACITY: f32 = 0.09;
const OUTLINE_OPACITY: f32 = 0.75;

// Lengths, compared with the size of the letters.
const ROW: f32 = 1.55;
const SIDE: f32 = 1.0;
const ABOVE_AND_BELOW: f32 = 0.4;
const ABOVE_TEXT: f32 = 0.3;
const STATUS_ROW: f32 = 1.2;
/// Every further row of the status line.
const NEXT_STATUS_ROW: f32 = 1.0;
const CORNER: f32 = 0.75;
const UNDERLINE: f32 = 0.09;
const DOT: f32 = 0.17;

/// A row that moves out at the top is gone after this part of its way, before it touches the edge.
const GONE_AFTER: f32 = 0.6;

/// Draws a panel with round corners and a thin edge.
fn draw_panel(width: usize, height: usize, corner: f32, edge: Ink, opacity: f32) -> Picture {
    let mut picture = Picture {
        width,
        height,
        pixels: vec![premultiplied(DARK, opacity); width * height],
    };

    let (half_width, half_height) = (width as f32 / 2.0, height as f32 / 2.0);
    let edge_reach = corner.ceil() as usize + 2;
    let near_edge =
        |index: usize, length: usize| index < edge_reach || index + edge_reach >= length;

    for row in 0..height {
        for column in 0..width {
            let is_inner = !near_edge(row, height) && !near_edge(column, width);
            if is_inner {
                continue;
            }

            // How far the middle of the pixel is inside the rounded rectangle.
            let from_middle_x = (column as f32 + 0.5 - half_width).abs() - half_width + corner;
            let from_middle_y = (row as f32 + 0.5 - half_height).abs() - half_height + corner;
            let around_corner = from_middle_x.max(0.0).hypot(from_middle_y.max(0.0));
            let beside = from_middle_x.max(from_middle_y).min(0.0);
            let depth = corner - around_corner - beside;

            let inside = (depth + 0.5).clamp(0.0, 1.0);
            let on_edge = (1.5 - (depth - 0.75).abs()).clamp(0.0, 1.0) * inside;
            picture.pixels[row * width + column] = premultiplied(DARK, opacity * inside);
            picture.blend(
                column as i32,
                row as i32,
                edge.color,
                edge.opacity * on_edge,
            );
        }
    }

    picture
}

/// The height of the status line, compared with the size of the letters.
fn status_height(panel: &Panel) -> f32 {
    STATUS_ROW + (panel.status_rows - 1.0) * NEXT_STATUS_ROW
}

/// The height of the whole panel, compared with the size of the letters.
fn panel_height(panel: &Panel) -> f32 {
    let above_text = ABOVE_TEXT * panel.rows.min(1.0);
    2.0 * ABOVE_AND_BELOW + above_text + ROW * panel.rows + status_height(panel)
}

/// The size of the letters with which the panel is at most `highest` pixels high. The person has
/// to see everything they are asked to allow, even if it is small.
fn fitting_size(panel: &Panel, wanted: f32, highest: f32) -> f32 {
    let most = highest / panel_height(panel);
    if wanted <= most {
        return wanted;
    }
    // Whole sizes, because every new size draws all letters again.
    most.floor().max(1.0)
}

/// What the background looks like. It is drawn again only when this changes.
#[derive(Clone, Copy, PartialEq)]
struct Backdrop {
    width: usize,
    height: usize,
    edge: Ink,
}

/// Turns frames into pixels.
pub struct Painter {
    font: FontArc,
    /// The size of the letters, if there is room for them.
    wanted_size: f32,
    size: f32,
    text: Lettering,
    status: Lettering,
    is_transparent: bool,
    backdrop: Option<(Backdrop, Picture)>,
}

impl Painter {
    /// `size` is the font size in pixels. The text and the status line use the same font.
    pub fn new(font: FontArc, size: f32) -> Painter {
        Painter {
            wanted_size: size,
            size,
            text: Lettering::new(font.clone(), size),
            status: Lettering::new(font.clone(), size * STATUS_SIZE),
            font,
            is_transparent: true,
            backdrop: None,
        }
    }

    /// Without a compositor nothing can be transparent.
    pub fn set_transparent(&mut self, is_transparent: bool) {
        if is_transparent != self.is_transparent {
            self.is_transparent = is_transparent;
            self.backdrop = None;
        }
    }

    /// Takes the size of letters with which the frame is at most `highest` pixels high.
    fn fit(&mut self, frame: &Frame, highest: f32) {
        let size = fitting_size(&frame.panel, self.wanted_size, highest);
        if size != self.size {
            self.size = size;
            self.text = Lettering::new(self.font.clone(), size);
            self.status = Lettering::new(self.font.clone(), size * STATUS_SIZE);
            self.backdrop = None;
        }
    }

    /// How many letters fit into a panel of this width.
    pub fn count_columns(&self, width: f32) -> usize {
        ((width - 2.0 * SIDE * self.size) / self.text.advance) as usize
    }

    /// Width and height of the panel in pixels.
    fn measure(&self, frame: &Frame) -> (usize, usize) {
        let panel = &frame.panel;
        let width = panel.columns * self.text.advance + 2.0 * SIDE * self.size;
        let height = panel_height(panel) * self.size;
        (width.round() as usize, height.round() as usize)
    }

    fn draw_backdrop(&mut self, frame: &Frame) -> Picture {
        let (width, height) = self.measure(frame);
        let outline = frame
            .status
            .as_ref()
            .filter(|status| status.line.is_outlined)
            .map_or(0.0, |status| status.opacity);
        let edge = if outline > 0.0 {
            Ink {
                color: GREEN,
                opacity: OUTLINE_OPACITY * outline,
            }
        } else {
            Ink {
                color: WHITE,
                opacity: EDGE_OPACITY,
            }
        };

        let wanted = Backdrop {
            width,
            height,
            edge,
        };
        if let Some((known, picture)) = &self.backdrop
            && *known == wanted
        {
            return picture.clone();
        }

        let (corner, opacity) = if self.is_transparent {
            (CORNER * self.size, PANEL_OPACITY)
        } else {
            (0.0, 1.0)
        };
        let picture = draw_panel(width, height, corner, edge, opacity);
        self.backdrop = Some((wanted, picture.clone()));
        picture
    }

    /// Paints a frame with at most `highest` rows of pixels.
    pub fn paint(&mut self, frame: &Frame, highest: usize) -> Picture {
        self.fit(frame, highest as f32);
        let mut picture = self.draw_backdrop(frame);
        self.put_text(&mut picture, frame);

        if let Some(status) = &frame.status {
            self.put_status(&mut picture, &frame.panel, status);
        }
        if let Some(sound) = &frame.sound {
            self.put_sound(&mut picture, sound);
        }

        if self.is_transparent && frame.panel.opacity < 1.0 {
            picture.fade(frame.panel.opacity);
        }
        picture
    }

    fn put_text(&mut self, picture: &mut Picture, frame: &Frame) {
        let left = SIDE * self.size;
        let top = (ABOVE_AND_BELOW + ABOVE_TEXT) * self.size;
        let letter_height = self.text.ascent + self.text.descent;
        let above_letter = (ROW * self.size - letter_height) / 2.0 + self.text.ascent;
        let thickness = (UNDERLINE * self.size).max(1.0).round();
        let below = ABOVE_AND_BELOW + status_height(&frame.panel);
        let bottom = picture.height as f32 - below * self.size;

        for glyph in &frame.glyphs {
            // While the panel closes, the text does not run into the status line.
            let baseline = top + glyph.row * ROW * self.size + above_letter;
            let above_bottom = (bottom - baseline) / self.size + 1.0;
            let below_top = 1.0 + glyph.row / GONE_AFTER;
            let inside = above_bottom.min(below_top).clamp(0.0, 1.0);
            let x = left + glyph.column * self.text.advance;
            let ink = Ink {
                opacity: glyph.ink.opacity * inside,
                ..glyph.ink
            };
            put_letter(picture, &mut self.text, glyph.letter, x, baseline, ink);

            if glyph.underline > 0.0 {
                let (color, offset) = match glyph.accent {
                    Accent::Speech => (GREEN, 0.28),
                    Accent::Change => ([0xff, 0xd1, 0x60], 0.28),
                    Accent::Removal => ([0xff, 0x72, 0x70], -0.23),
                };
                let y = (baseline + offset * self.size).round();
                let edges = x.round()..(x + self.text.advance).round();
                picture.fill(edges, y..y + thickness, color, glyph.underline * inside);
            }
        }
    }

    fn put_words(&mut self, picture: &mut Picture, words: &str, (x, middle): (f32, f32), ink: Ink) {
        let baseline = middle + self.status.ascent * 0.36;
        for (index, letter) in words.chars().enumerate() {
            let x = x + index as f32 * self.status.advance;
            put_letter(picture, &mut self.status, letter, x, baseline, ink);
        }
    }

    /// The middle of the lowest row of the status line.
    fn last_middle(&self, picture: &Picture) -> f32 {
        picture.height as f32 - (ABOVE_AND_BELOW + STATUS_ROW / 2.0) * self.size
    }

    fn put_status(&mut self, picture: &mut Picture, panel: &Panel, status: &ShownStatus) {
        let line = &status.line;
        let color = match line.tone {
            Tone::Listening => GREEN,
            Tone::Calm => GREY,
            Tone::Waiting => AMBER,
            Tone::Broken => RED,
        };
        let left = SIDE * self.size;
        let above_last = (panel.status_rows - 1.0) * NEXT_STATUS_ROW * self.size;
        let middle = self.last_middle(picture) - above_last;
        let radius = DOT * self.size;
        picture.fill_circle(left + radius, middle, radius, color, status.opacity);

        let x = left + 2.0 * self.status.advance;
        for (index, row) in status.rows.iter().enumerate() {
            let middle = middle + index as f32 * NEXT_STATUS_ROW * self.size;
            let ink = |color, opacity| Ink {
                color,
                opacity: opacity * status.opacity,
            };

            let after_text = if row.text.is_empty() {
                0.0
            } else {
                part_columns(&row.text) * self.text.advance
            };
            self.put_words(picture, &row.text, (x, middle), ink(WHITE, 0.85));
            self.put_words(picture, &row.hint, (x + after_text, middle), ink(GREY, 1.0));
        }

        if let Some(time_left) = status.time_left {
            let width = (picture.width as f32 - 2.0 * left) * time_left;
            let y = picture.height as f32 - 0.3 * self.size;
            let thickness = (UNDERLINE * self.size).max(1.0);
            let edges = left..left + width;
            picture.fill(edges, y..y + thickness, GREEN, status.opacity);
        }
    }

    /// The meaning of a sound stands at the right end, out of the way.
    fn put_sound(&mut self, picture: &mut Picture, sound: &ShownSound) {
        let right = picture.width as f32 - SIDE * self.size;
        let width = sound.name.chars().count() as f32 * self.status.advance;
        let ink = Ink {
            color: GREY,
            opacity: 0.8 * sound.opacity,
        };
        let place = (right - width, self.last_middle(picture));
        self.put_words(picture, sound.name, place, ink);
    }
}

fn put_letter(
    picture: &mut Picture,
    lettering: &mut Lettering,
    letter: char,
    x: f32,
    baseline: f32,
    ink: Ink,
) {
    let (whole, mask) = lettering.mask(letter, x);
    let (left, top) = (whole + mask.left, baseline.round() as i32 + mask.top);

    for (row, shares) in mask.coverage.chunks_exact(mask.width).enumerate() {
        for (column, share) in shares.iter().enumerate() {
            let (x, y) = (left + column as i32, top + row as i32);
            picture.blend(x, y, ink.color, ink.opacity * share);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_question_below_three_rows_of_speech_fits() {
        let panel = |status_rows| Panel {
            columns: 24.0,
            rows: 3.0,
            status_rows,
            opacity: 1.0,
        };

        assert_eq!(fitting_size(&panel(1.0), 21.0, 984.0), 21.0);
        for rows in [10.0, 40.0] {
            for highest in [624.0, 984.0] {
                let size = fitting_size(&panel(rows), 100.0, highest);
                assert!(size * panel_height(&panel(rows)) <= highest);
                assert!((size + 1.0) * panel_height(&panel(rows)) > highest);
            }
        }
    }
}
