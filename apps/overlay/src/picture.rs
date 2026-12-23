//! A rectangle of pixels, and how shapes and letters mix into it.

use std::ops::Range;

/// Pixels as X wants them for a window with transparency: `0xAARRGGBB`, the colours already
/// multiplied by the opacity.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u32>,
}

/// A part of a picture.
#[derive(Clone, Debug, PartialEq)]
pub struct Area {
    pub columns: Range<usize>,
    pub rows: Range<usize>,
}

/// `color` with an opacity from 0 to 1.
pub fn premultiplied(color: [u8; 3], opacity: f32) -> u32 {
    let part = |value: u8| (f32::from(value) * opacity).round() as u32;
    let alpha = (255.0 * opacity).round() as u32;
    alpha << 24 | part(color[0]) << 16 | part(color[1]) << 8 | part(color[2])
}

/// Every part of the pixel times `share` / 256.
fn scaled(pixel: u32, share: u32) -> u32 {
    let outer = ((pixel >> 8) & 0x00ff_00ff) * share;
    let inner = ((pixel & 0x00ff_00ff) * share) >> 8;
    (outer & 0xff00_ff00) | (inner & 0x00ff_00ff)
}

impl Picture {
    pub fn blend(&mut self, x: i32, y: i32, color: [u8; 3], opacity: f32) {
        let inside = (0..self.width as i32).contains(&x) && (0..self.height as i32).contains(&y);
        if !inside || opacity <= 0.0 {
            return;
        }

        let pixel = &mut self.pixels[y as usize * self.width + x as usize];
        let above = premultiplied(color, opacity);
        *pixel = above + scaled(*pixel, 256 - (above >> 24) - (above >> 31));
    }

    /// Fills a rectangle whose edges may lie inside pixels.
    pub fn fill(&mut self, x: Range<f32>, y: Range<f32>, color: [u8; 3], opacity: f32) {
        let covered = |pixel: i32, range: &Range<f32>| {
            let begin = range.start.max(pixel as f32);
            let end = range.end.min(pixel as f32 + 1.0);
            (end - begin).max(0.0)
        };

        for row in y.start.floor() as i32..y.end.ceil() as i32 {
            for column in x.start.floor() as i32..x.end.ceil() as i32 {
                let share = covered(column, &x) * covered(row, &y);
                self.blend(column, row, color, opacity * share);
            }
        }
    }

    pub fn fill_circle(&mut self, x: f32, y: f32, radius: f32, color: [u8; 3], opacity: f32) {
        let reach = radius + 1.0;
        for row in (y - reach).floor() as i32..(y + reach).ceil() as i32 {
            for column in (x - reach).floor() as i32..(x + reach).ceil() as i32 {
                let distance = (column as f32 + 0.5 - x).hypot(row as f32 + 0.5 - y);
                let share = (radius + 0.5 - distance).clamp(0.0, 1.0);
                self.blend(column, row, color, opacity * share);
            }
        }
    }

    /// Makes the whole picture more transparent.
    pub fn fade(&mut self, opacity: f32) {
        let share = (opacity * 256.0).round() as u32;
        for pixel in &mut self.pixels {
            *pixel = scaled(*pixel, share);
        }
    }

    /// The smallest area that holds every difference from `before`.
    pub fn changed_since(&self, before: &Picture) -> Option<Area> {
        if (self.width, self.height) != (before.width, before.height) {
            return Some(Area {
                columns: 0..self.width,
                rows: 0..self.height,
            });
        }

        let mut area: Option<Area> = None;
        let rows = self
            .pixels
            .chunks_exact(self.width)
            .zip(before.pixels.chunks_exact(self.width));

        for (index, (new, old)) in rows.enumerate() {
            if new == old {
                continue;
            }

            let differs = |column: &usize| new[*column] != old[*column];
            let first = (0..self.width).find(differs).unwrap_or(0);
            let last = (0..self.width).rfind(differs).unwrap_or(0);
            let known = area.get_or_insert(Area {
                columns: first..last + 1,
                rows: index..index + 1,
            });
            known.columns.start = known.columns.start.min(first);
            known.columns.end = known.columns.end.max(last + 1);
            known.rows.end = index + 1;
        }

        area
    }

    /// The pixels of an area, row by row, as bytes.
    pub fn bytes_of(&self, area: &Area) -> Vec<u8> {
        area.rows
            .clone()
            .flat_map(|row| {
                let start = row * self.width;
                &self.pixels[start + area.columns.start..start + area.columns.end]
            })
            .flat_map(|pixel| pixel.to_ne_bytes())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blank(width: usize, height: usize) -> Picture {
        Picture {
            width,
            height,
            pixels: vec![0; width * height],
        }
    }

    #[test]
    fn full_opacity_replaces_and_none_keeps() {
        let mut picture = blank(2, 1);
        picture.blend(0, 0, [10, 20, 30], 1.0);
        picture.blend(0, 0, [200, 200, 200], 0.0);
        picture.blend(5, 5, [1, 2, 3], 1.0);

        assert_eq!(picture.pixels, [0xff0a_141e, 0]);
    }

    #[test]
    fn colours_never_exceed_the_opacity() {
        let mut picture = blank(1, 1);
        for _ in 0..50 {
            picture.blend(0, 0, [255, 255, 255], 0.3);
        }
        picture.fade(0.5);

        let [alpha, red, ..] = picture.pixels[0].to_be_bytes();
        assert!(red <= alpha && (126..=128).contains(&alpha));
    }

    #[test]
    fn only_what_changed_is_reported() {
        let before = blank(6, 5);
        let mut after = before.clone();
        assert_eq!(after.changed_since(&before), None);

        after.blend(4, 1, [9, 9, 9], 1.0);
        after.blend(2, 3, [9, 9, 9], 1.0);
        let area = after.changed_since(&before);
        let expected = Area {
            columns: 2..5,
            rows: 1..4,
        };
        assert_eq!(area, Some(expected.clone()));
        assert_eq!(after.bytes_of(&expected).len(), 3 * 3 * 4);
    }
}
