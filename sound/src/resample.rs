//! Converts between sample rates with a windowed sinc filter.

use std::f64::consts::PI;
use std::ops::RangeInclusive;

/// The sample rates that files and voices may have.
pub const USUAL_RATES: RangeInclusive<u32> = 8_000..=192_000;
/// Reach of the filter to each side, in zero crossings.
const REACH: f64 = 24.0;

fn greatest_common_divisor(left: usize, right: usize) -> usize {
    if right == 0 {
        left
    } else {
        greatest_common_divisor(right, left % right)
    }
}

fn sinc(x: f64) -> f64 {
    if x == 0.0 {
        1.0
    } else {
        (PI * x).sin() / (PI * x)
    }
}

/// Fades the filter out towards its ends. `x` runs from -1 to 1.
fn blackman_window(x: f64) -> f64 {
    if x.abs() >= 1.0 {
        0.0
    } else {
        0.42 + 0.5 * (PI * x).cos() + 0.08 * (2.0 * PI * x).cos()
    }
}

/// The filter weights for an output sample that lies `offset` after an input sample.
pub fn filter_weights(offset: f64, cutoff: f64, half_length: usize) -> Vec<f32> {
    let weights: Vec<f64> = (0..2 * half_length)
        .map(|tap| {
            let distance = tap as f64 - (half_length - 1) as f64 - offset;
            sinc(cutoff * distance) * blackman_window(distance / half_length as f64)
        })
        .collect();

    // Each set adds up to 1, so a constant stays exactly constant.
    let sum: f64 = weights.iter().sum();
    weights.iter().map(|weight| (weight / sum) as f32).collect()
}

/// Converts sound that arrives in parts.
pub struct Resampler {
    /// Input samples to go forward per output sample, as a fraction: `step / filters.len()`.
    step: usize,
    /// One filter for each position between two input samples.
    filters: Vec<Vec<f32>>,
    /// Input that later output still needs, beginning with silence.
    input: Vec<f32>,
    /// Where the next output sample lies in `input`, in units of `1 / filters.len()`.
    position: usize,
    samples_in: usize,
    samples_out: usize,
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Resampler {
        let (from, to) = (from as usize, to as usize);
        let divisor = greatest_common_divisor(from, to);
        let (step, phases) = (from / divisor, to / divisor);

        // Going down, remove what the lower rate cannot hold.
        let cutoff = if to >= from {
            1.0
        } else {
            0.95 * to as f64 / from as f64
        };
        let half_length = (REACH / cutoff).ceil() as usize;
        Resampler {
            step,
            filters: (0..phases)
                .map(|phase| filter_weights(phase as f64 / phases as f64, cutoff, half_length))
                .collect(),
            input: vec![0.0; half_length - 1],
            position: 0,
            samples_in: 0,
            samples_out: 0,
        }
    }

    pub fn convert(&mut self, samples: &[f32]) -> Vec<f32> {
        self.samples_in += samples.len();
        self.input.extend_from_slice(samples);

        let phases = self.filters.len();
        let mut output = Vec::with_capacity(samples.len() * phases / self.step + 1);
        loop {
            let filter = &self.filters[self.position % phases];
            let first = self.position / phases;
            let Some(input) = self.input.get(first..first + filter.len()) else {
                break;
            };
            output.push(
                filter
                    .iter()
                    .zip(input)
                    .map(|(weight, sample)| weight * sample)
                    .sum(),
            );
            self.position += self.step;
        }

        let used = (self.position / phases).min(self.input.len());
        self.input.drain(..used);
        self.position -= used * phases;
        self.samples_out += output.len();
        output
    }

    /// The end of the sound, which had to wait for what might follow. Afterwards a new one can
    /// begin.
    pub fn finish(&mut self) -> Vec<f32> {
        let expected = (self.samples_in * self.filters.len()).div_ceil(self.step);
        let missing = expected - self.samples_out;
        let mut rest = self.convert(&vec![0.0; self.filters[0].len()]);
        rest.truncate(missing);

        self.input = vec![0.0; self.filters[0].len() / 2 - 1];
        self.position = 0;
        self.samples_in = 0;
        self.samples_out = 0;
        rest
    }
}

pub fn resample(samples: &[f32], from: u32, to: u32) -> Vec<f32> {
    let mut resampler = Resampler::new(from, to);
    let mut output = resampler.convert(samples);
    output.extend(resampler.finish());
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(hertz: f64, rate: u32) -> Vec<f32> {
        (0..rate / 4)
            .map(|index| (2.0 * PI * hertz * f64::from(index) / f64::from(rate)).sin() as f32)
            .collect()
    }

    #[test]
    fn keeps_pitch_level_and_timing() {
        for from in [16_000, 22_050, 24_000, 44_100, 96_000] {
            let converted = resample(&sine(1000.0, from), from, 48_000);
            let expected = sine(1000.0, 48_000);
            assert!(converted.len().abs_diff(expected.len()) <= 1, "{from}");

            let inside = 500..expected.len() - 500;
            let worst = inside
                .map(|index| (converted[index] - expected[index]).abs())
                .fold(0.0, f32::max);
            assert!(worst < 0.002, "{from} Hz is off by {worst}");
        }
    }

    #[test]
    fn removes_what_the_lower_rate_cannot_hold() {
        let converted = resample(&sine(30_000.0, 96_000), 96_000, 48_000);
        let loudest = converted[500..converted.len() - 500]
            .iter()
            .fold(0f32, |peak, sample| peak.max(sample.abs()));
        assert!(loudest < 0.001, "{loudest}");
    }

    #[test]
    fn parts_of_any_size_give_the_same_as_the_whole() {
        let whole = sine(700.0, 22_050);
        let mut resampler = Resampler::new(22_050, 48_000);
        let mut output = Vec::new();
        let mut rest = whole.as_slice();
        for size in [1, 2, 500, 0, 3, 1024].into_iter().cycle() {
            let (part, later) = rest.split_at(size.min(rest.len()));
            output.extend(resampler.convert(part));
            rest = later;
            if rest.is_empty() {
                break;
            }
        }
        output.extend(resampler.finish());
        assert_eq!(output, resample(&whole, 22_050, 48_000));
    }
}
