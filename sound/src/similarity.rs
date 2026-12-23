//! Estimates how much two sounds are alike.
//!
//! Each sound becomes a picture: which tones are heard, how loud, every hundredth of a second.
//! Two sounds are alike as far as their pictures cover each other.

use std::f32::consts::TAU;

use crate::SAMPLE_RATE;

const LOWEST_HERTZ: f32 = 200.0;
const TONES_PER_OCTAVE: f32 = 6.0;
/// Almost six octaves, up to 11.4 kHz.
const TONES: usize = 36;
/// Each tone is measured over this many of its waves, which is just enough to tell neighbours.
const WAVES: f32 = 8.0;
const SAMPLES_PER_COLUMN: usize = SAMPLE_RATE as usize / 100;
/// Half of the longest look. A sound is still seen this long after its end.
const AFTERGLOW: usize = (WAVES * SAMPLE_RATE as f32 / LOWEST_HERTZ / 2.0) as usize;
/// What is quieter than the loudest tone by more than this is not in the picture.
const RANGE_DB: f32 = 40.0;

/// Independent of how loud the whole sound is.
pub struct Picture {
    columns: Vec<[f32; TONES]>,
}

/// How loud a tone is around one moment.
fn measure_tone(samples: &[f32], moment: usize, hertz: f32, length: usize) -> f32 {
    let (mut sine, mut cosine) = (0.0, 0.0);
    for step in 0..length {
        let Some(index) = (moment + step).checked_sub(length / 2) else {
            continue;
        };
        let Some(sample) = samples.get(index) else {
            break;
        };
        let window = 1.0 - (TAU * step as f32 / length as f32).cos();
        let angle = TAU * hertz * step as f32 / SAMPLE_RATE as f32;
        sine += sample * window * angle.sin();
        cosine += sample * window * angle.cos();
    }
    f32::hypot(sine, cosine) / length as f32
}

/// How loud a tone is during one column.
fn measure_column(samples: &[f32], start: usize, hertz: f32) -> f32 {
    let length = (WAVES * SAMPLE_RATE as f32 / hertz) as usize;
    // Eight waves of a high tone are shorter than a column, so it takes several looks.
    let step = SAMPLES_PER_COLUMN.min(length / 2);
    let moments = (start..start + SAMPLES_PER_COLUMN).step_by(step);
    let count = moments.len() as f32;
    let squares = moments.map(|moment| measure_tone(samples, moment, hertz, length).powi(2));
    (squares.sum::<f32>() / count).sqrt()
}

impl Picture {
    pub fn of(samples: &[f32]) -> Picture {
        let mut columns: Vec<[f32; TONES]> = (0..samples.len() + AFTERGLOW)
            .step_by(SAMPLES_PER_COLUMN)
            .map(|start| {
                std::array::from_fn(|tone| {
                    let hertz = LOWEST_HERTZ * 2f32.powf(tone as f32 / TONES_PER_OCTAVE);
                    measure_column(samples, start, hertz)
                })
            })
            .collect();

        let loudest = columns.iter().flatten().copied().fold(0.0, f32::max);
        for value in columns.iter_mut().flatten() {
            let decibels = 20.0 * (*value / loudest).log10();
            // Silence gives no number at all, and `max` turns that into zero as well.
            *value = (1.0 + decibels / RANGE_DB).max(0.0);
        }
        Picture { columns }
    }

    fn size(&self) -> f32 {
        let squares = self.columns.iter().flatten().map(|value| value * value);
        squares.sum::<f32>().sqrt()
    }

    /// 0 for sounds that have nothing in common, 1 for the same sound at any level.
    pub fn similarity(&self, other: &Picture) -> f32 {
        let common: f32 = self
            .columns
            .iter()
            .flatten()
            .zip(other.columns.iter().flatten())
            .map(|(one, another)| one * another)
            .sum();
        let sizes = self.size() * other.size();
        if sizes == 0.0 { 0.0 } else { common / sizes }
    }
}
