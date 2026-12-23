//! Converts between sample rates with a windowed sinc filter.

use std::f64::consts::PI;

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
fn filter_weights(offset: f64, cutoff: f64, half_length: usize) -> Vec<f32> {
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

pub fn resample(samples: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to {
        return samples.to_vec();
    }

    let (from, to) = (from as usize, to as usize);
    let divisor = greatest_common_divisor(from, to);
    let (step, phases) = (from / divisor, to / divisor);

    // Going down, remove what the lower rate cannot hold.
    let cutoff = if to > from {
        1.0
    } else {
        0.95 * to as f64 / from as f64
    };
    let half_length = (REACH / cutoff).ceil() as usize;
    let filters: Vec<Vec<f32>> = (0..phases)
        .map(|phase| filter_weights(phase as f64 / phases as f64, cutoff, half_length))
        .collect();

    let output_length = (samples.len() * phases).div_ceil(step);
    (0..output_length)
        .map(|index| {
            let position = index * step;
            let filter = &filters[position % phases];
            let newest = position / phases + half_length;
            filter
                .iter()
                .enumerate()
                .filter_map(|(tap, weight)| {
                    let input = (newest + tap).checked_sub(2 * half_length - 1)?;
                    Some(weight * samples.get(input)?)
                })
                .sum()
        })
        .collect()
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
}
