//! Keeps the sum of all sounds below the loudest level allowed.
//!
//! It looks a millisecond ahead and turns the level down before a peak arrives, instead of
//! cutting the peak off. Sound that is quiet enough passes unchanged.

use crate::SAMPLE_RATE;
use crate::resample::filter_weights;

/// -2.5 dBTP. The height between samples is an estimate, and this keeps the result below -2.
const CEILING: f32 = 0.75;
/// Turning back up over a tenth of a second is not heard as pumping.
const RELEASE_PER_SAMPLE: f32 = 10.0 / SAMPLE_RATE as f32;

/// The wave between two samples can be higher than both, so it is looked at in quarters.
const QUARTERS: usize = 4;
const REACH: usize = 6;
/// Over this many samples the level is turned down.
const ATTACK: usize = 43;
/// How much later everything comes out: one millisecond.
pub const DELAY: usize = REACH + ATTACK - 1;

/// The last `LENGTH` values.
struct Recent<const LENGTH: usize> {
    values: [f32; LENGTH],
    newest: usize,
}

impl<const LENGTH: usize> Recent<LENGTH> {
    fn filled_with(value: f32) -> Self {
        Recent {
            values: [value; LENGTH],
            newest: 0,
        }
    }

    fn push(&mut self, value: f32) {
        self.newest = (self.newest + 1) % LENGTH;
        self.values[self.newest] = value;
    }

    /// The value from `steps` pushes ago.
    fn back(&self, steps: usize) -> f32 {
        self.values[(self.newest + LENGTH - steps) % LENGTH]
    }

    fn lowest(&self) -> f32 {
        self.values.iter().copied().fold(f32::INFINITY, f32::min)
    }

    fn mean(&self) -> f32 {
        self.values.iter().sum::<f32>() / LENGTH as f32
    }
}

pub struct Limiter {
    between: [Vec<f32>; QUARTERS - 1],
    samples: Recent<{ DELAY + 1 }>,
    needed: Recent<ATTACK>,
    smoothed: Recent<ATTACK>,
    gain: f32,
}

impl Limiter {
    pub fn new() -> Limiter {
        Limiter {
            between: [1, 2, 3]
                .map(|quarter| filter_weights(quarter as f64 / QUARTERS as f64, 1.0, REACH)),
            samples: Recent::filled_with(0.0),
            needed: Recent::filled_with(1.0),
            smoothed: Recent::filled_with(1.0),
            gain: 1.0,
        }
    }

    /// The height of the wave at the sample `REACH` ago and up to the next one.
    fn find_peak(&self) -> f32 {
        let wave = self.between.iter().map(|weights| {
            let oldest = 2 * REACH - 1;
            weights
                .iter()
                .enumerate()
                .map(|(tap, weight)| weight * self.samples.back(oldest - tap))
                .sum::<f32>()
        });
        wave.fold(self.samples.back(REACH).abs(), |peak, height| {
            peak.max(height.abs())
        })
    }

    /// Takes a sample and returns the one from [`DELAY`] samples ago.
    pub fn next(&mut self, sample: f32) -> f32 {
        self.samples.push(sample);
        self.needed.push((CEILING / self.find_peak()).min(1.0));

        // The lowest gain of the last samples holds long enough for the mean to reach it.
        self.gain = (self.gain + RELEASE_PER_SAMPLE).min(self.needed.lowest());
        self.smoothed.push(self.gain);
        self.samples.back(DELAY) * self.smoothed.mean()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::level::true_peak;

    fn limit(input: impl Iterator<Item = f32>) -> Vec<f32> {
        let mut limiter = Limiter::new();
        input.map(|sample| limiter.next(sample)).collect()
    }

    /// Bursts of several tones that differ in level, up to four times full scale.
    fn loud_mixture() -> impl Iterator<Item = f32> {
        (0..48_000).map(|index| {
            let time = index as f32 / 48_000.0;
            let level = [0.3, 4.0, 0.9, 1.7][index / 3000 % 4];
            let tones = [180.0, 1330.0, 5210.0, 11_900.0];
            level
                * tones
                    .map(|hertz| (time * hertz * std::f32::consts::TAU).sin())
                    .iter()
                    .sum::<f32>()
                / 4.0
        })
    }

    #[test]
    fn nothing_is_louder_than_the_ceiling() {
        let peak = true_peak(&limit(loud_mixture()));
        assert!((-3.0..=-2.0).contains(&peak), "{peak} dBTP");
    }

    #[test]
    fn quiet_sound_passes_unchanged_but_later() {
        let quiet: Vec<f32> = loud_mixture().map(|sample| sample * 0.15).collect();
        let output = limit(quiet.iter().copied());
        assert_eq!(output[DELAY..], quiet[..quiet.len() - DELAY]);
    }
}
