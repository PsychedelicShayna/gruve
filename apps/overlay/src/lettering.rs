//! Finds a font of equal letter widths and turns its letters into dots.

use std::{collections::HashMap, fs, io, process::Command};

use ab_glyph::{Font, FontArc, FontVec, PxScale, ScaleFont, point};

/// Letters are drawn at quarters of a pixel, so that they glide instead of tick.
const STEPS_PER_PIXEL: f32 = 4.0;

/// How much of every pixel a letter covers.
pub struct Mask {
    pub left: i32,
    pub top: i32,
    pub width: usize,
    pub coverage: Vec<f32>,
}

/// Loads the font that the system uses for `family`.
pub fn load_font(family: &str) -> io::Result<FontArc> {
    let found = Command::new("fc-match")
        .args(["--format", "%{index} %{file}", family])
        .output()?;
    let answer = String::from_utf8_lossy(&found.stdout);
    let (index, file) = answer
        .split_once(' ')
        .ok_or_else(|| io::Error::other(format!("fc-match knows no font for {family:?}")))?;

    // The upper half of the number names a variant, which is not needed here.
    let index = index.parse::<u32>().unwrap_or(0) & 0xffff;
    FontVec::try_from_vec_and_index(fs::read(file)?, index)
        .map(FontArc::new)
        .map_err(|_| io::Error::other(format!("{file} is not a usable font")))
}

/// One font in one size. It remembers every letter it has drawn.
pub struct Lettering {
    font: FontArc,
    scale: PxScale,
    /// The width of every letter.
    pub advance: f32,
    pub ascent: f32,
    pub descent: f32,
    masks: HashMap<(char, u8), Mask>,
}

impl Lettering {
    /// `size` is the font size in pixels.
    pub fn new(font: FontArc, size: f32) -> Lettering {
        let units = font.units_per_em().unwrap_or(1000.0);
        let scale = PxScale::from(size * font.height_unscaled() / units);
        let scaled = font.as_scaled(scale);
        let advance = scaled.h_advance(scaled.glyph_id('m'));
        let (ascent, descent) = (scaled.ascent(), -scaled.descent());

        Lettering {
            font,
            scale,
            advance,
            ascent,
            descent,
            masks: HashMap::new(),
        }
    }

    /// The dots of a letter whose left end is at `x`, and the whole pixel they count from.
    pub fn mask(&mut self, letter: char, x: f32) -> (i32, &Mask) {
        let steps = (x * STEPS_PER_PIXEL).round() as i32;
        let whole = steps.div_euclid(STEPS_PER_PIXEL as i32);
        let step = steps.rem_euclid(STEPS_PER_PIXEL as i32) as u8;
        let (font, scale) = (&self.font, self.scale);

        let mask = self.masks.entry((letter, step)).or_insert_with(|| {
            let offset = point(f32::from(step) / STEPS_PER_PIXEL, 0.0);
            let glyph = font.glyph_id(letter).with_scale_and_position(scale, offset);
            let Some(outline) = font.outline_glyph(glyph) else {
                return Mask {
                    left: 0,
                    top: 0,
                    width: 1,
                    coverage: Vec::new(),
                };
            };

            let bounds = outline.px_bounds();
            let width = (bounds.width() as usize).max(1);
            let mut coverage = vec![0.0; width * bounds.height() as usize];
            outline.draw(|column, row, share| {
                coverage[row as usize * width + column as usize] = share.min(1.0);
            });
            Mask {
                left: bounds.min.x as i32,
                top: bounds.min.y as i32,
                width,
                coverage,
            }
        });

        (whole, mask)
    }
}
