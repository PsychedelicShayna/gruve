//! Text measurement with the same font files the browser draws with, so layout is decided here and nowhere else.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use serde::Serialize;
use ttf_parser::{Face, Tag};

/// The typefaces the painter has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Font {
    /// Figtree: everything written on the canvas.
    Body,
    /// Patrick Hand: handwriting.
    Hand,
}

/// How a run of text is set.
#[derive(Clone, Copy, Debug)]
pub struct Style {
    pub font: Font,
    pub size: f32,
    pub weight: u16,
}

impl Style {
    pub const fn body(size: f32, weight: u16) -> Self {
        Self { font: Font::Body, size, weight }
    }
}

fn face(font: Font, weight: u16) -> &'static Face<'static> {
    static FACES: OnceLock<Mutex<HashMap<(Font, u16), &'static Face<'static>>>> = OnceLock::new();
    let mut faces = FACES.get_or_init(Default::default).lock().unwrap();
    faces.entry((font, weight)).or_insert_with(|| {
        let bytes: &'static [u8] = match font {
            Font::Body => include_bytes!("../web/fonts/Figtree.ttf"),
            Font::Hand => include_bytes!("../web/fonts/PatrickHand.ttf"),
        };
        let mut face = Face::parse(bytes, 0).expect("bundled fonts parse");
        face.set_variation(Tag::from_bytes(b"wght"), f32::from(weight));
        // One face per font and weight, for the life of the process.
        Box::leak(Box::new(face))
    })
}

/// Width of one line in canvas units.
pub fn width(text: &str, style: Style) -> f32 {
    let face = face(style.font, style.weight);
    let em = f32::from(face.units_per_em());
    let units: f32 = text
        .chars()
        .map(|c| match face.glyph_index(c).and_then(|g| face.glyph_hor_advance(g)) {
            Some(advance) => f32::from(advance),
            // Emoji and other scripts come from a system font, where a full em is a safe guess.
            None if c.is_control() || c == '\u{fe0f}' || c == '\u{200d}' => 0.0,
            None => em * 1.05,
        })
        .sum();
    units / em * style.size
}

/// Breaks text into lines no wider than `max`. A word that is too long on its own is split.
pub fn wrap(text: &str, style: Style, max: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.trim_end().split('\n') {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            let joined = if line.is_empty() { word.to_owned() } else { format!("{line} {word}") };
            if width(&joined, style) <= max {
                line = joined;
                continue;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            for c in word.chars() {
                line.push(c);
                if width(&line, style) > max && line.chars().count() > 1 {
                    line.pop();
                    lines.push(std::mem::replace(&mut line, c.to_string()));
                }
            }
        }
        lines.push(line);
    }
    lines
}

/// Shortens a line to fit, ending it with an ellipsis.
pub fn clip(text: &str, style: Style, max: f32) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if width(&text, style) <= max {
        return text;
    }
    let mut kept = String::new();
    for c in text.chars() {
        kept.push(c);
        if width(&format!("{kept}…"), style) > max {
            kept.pop();
            break;
        }
    }
    format!("{}…", kept.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: Style = Style::body(16.0, 400);

    #[test]
    fn wider_words_and_heavier_weights_take_more_room() {
        assert!(width("mmmm", BODY) > width("iiii", BODY));
        assert!(width("Canvas", Style::body(16.0, 700)) > width("Canvas", BODY));
    }

    #[test]
    fn wrapping_respects_the_limit_and_keeps_every_word() {
        let text = "Whoever speaks first decides where the conversation goes";
        let lines = wrap(text, BODY, 140.0);
        assert!(lines.len() > 1);
        assert!(lines.iter().all(|l| width(l, BODY) <= 140.0));
        assert_eq!(lines.join(" "), text);
    }

    #[test]
    fn a_word_longer_than_the_line_is_split_without_loss() {
        let lines = wrap("Donaudampfschifffahrtsgesellschaft", BODY, 80.0);
        assert!(lines.len() > 1);
        assert_eq!(lines.concat(), "Donaudampfschifffahrtsgesellschaft");
    }

    #[test]
    fn line_breaks_in_the_text_are_kept() {
        assert_eq!(wrap("one\n\ntwo", BODY, 500.0), ["one", "", "two"]);
    }

    #[test]
    fn clipping_marks_what_was_cut() {
        assert_eq!(clip("short", BODY, 200.0), "short");
        let clipped = clip("a rather long title for a small place", BODY, 90.0);
        assert!(clipped.ends_with('…') && width(&clipped, BODY) <= 90.0);
    }
}
