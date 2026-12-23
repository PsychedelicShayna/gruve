//! Reads the notes of a cue, such as `D6:70 .40 G6:90`.

use anyhow::{Context, Result, bail, ensure};

/// Shorter notes would be a click.
const SHORTEST_NOTE_MS: u32 = 30;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Note { hertz: f64, ms: u32 },
    Buzz { ms: u32 },
    Gap { ms: u32 },
}

impl Part {
    pub fn ms(self) -> u32 {
        match self {
            Part::Note { ms, .. } | Part::Buzz { ms } | Part::Gap { ms } => ms,
        }
    }
}

/// The pitch of a name such as `D6` or `G#4`, tuned to A4 = 440 Hz.
fn parse_pitch(name: &str) -> Option<f64> {
    let letter = name.chars().next()?;
    let semitone = match letter {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };

    let after_letter = &name[1..];
    let (sharp, octave) = match after_letter.strip_prefix('#') {
        Some(octave) => (1, octave),
        None => (0, after_letter),
    };
    let octave: i32 = octave
        .parse()
        .ok()
        .filter(|octave| (0..=8).contains(octave))?;

    let semitones_above_a4 = (octave - 4) * 12 + semitone + sharp - 9;
    Some(440.0 * 2f64.powf(f64::from(semitones_above_a4) / 12.0))
}

fn parse_part(word: &str) -> Result<Part> {
    if let Some(ms) = word.strip_prefix('.') {
        let ms = ms.parse().context("a gap looks like .40")?;
        return Ok(Part::Gap { ms });
    }

    let (name, ms) = word.split_once(':').context("a note looks like D6:70")?;
    let ms = ms.parse().context("a note looks like D6:70")?;
    ensure!(
        ms >= SHORTEST_NOTE_MS,
        "a note lasts at least {SHORTEST_NOTE_MS} ms"
    );

    if name == "buzz" {
        return Ok(Part::Buzz { ms });
    }

    let hertz = parse_pitch(name).with_context(|| format!("unknown note {name:?}"))?;
    Ok(Part::Note { hertz, ms })
}

pub fn parse_score(notes: &str) -> Result<Vec<Part>> {
    let parts = notes
        .split_whitespace()
        .map(|word| parse_part(word).with_context(|| format!("in {word:?}")))
        .collect::<Result<Vec<_>>>()?;

    if parts.iter().all(|part| matches!(part, Part::Gap { .. })) {
        bail!("no notes");
    }
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_notes_gaps_and_buzzes() {
        let score = parse_score("A4:45 .30 buzz:130").unwrap();
        assert_eq!(
            score,
            [
                Part::Note {
                    hertz: 440.0,
                    ms: 45
                },
                Part::Gap { ms: 30 },
                Part::Buzz { ms: 130 }
            ]
        );
    }

    #[test]
    fn tunes_notes_to_concert_pitch() {
        for (name, expected) in [
            ("D4", 293.7),
            ("G#4", 415.3),
            ("C5", 523.3),
            ("A5", 880.0),
            ("G6", 1568.0),
        ] {
            let hertz = parse_pitch(name).unwrap();
            assert!((hertz - expected).abs() < 0.05, "{name} is {hertz} Hz");
        }
    }

    #[test]
    fn refuses_what_it_cannot_play() {
        for notes in [
            "", ".40", "D6", "D6:", "H4:100", "D9:100", "é4:100", "D6:5", "D6:-70", "buzz",
        ] {
            assert!(parse_score(notes).is_err(), "{notes:?}");
        }
    }
}
