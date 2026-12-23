//! Measures and sets how loud a cue gets.

use crate::SAMPLE_RATE;
use crate::resample::resample;

/// The wave between two samples can be higher than both. Four times the rate finds nearly all of it.
const OVERSAMPLING: u32 = 4;

pub fn decibels_to_gain(decibels: f64) -> f32 {
    10f64.powf(decibels / 20.0) as f32
}

/// The highest point of the wave in dBTP. Silence is minus infinity.
pub fn true_peak(samples: &[f32]) -> f64 {
    let highest = resample(samples, SAMPLE_RATE, OVERSAMPLING * SAMPLE_RATE)
        .iter()
        .fold(0f32, |highest, sample| highest.max(sample.abs()));
    20.0 * f64::from(highest).log10()
}

pub fn scale_to_peak(samples: &mut [f32], peak_dbtp: f64) {
    let gain = decibels_to_gain(peak_dbtp - true_peak(samples));
    for sample in samples {
        *sample *= gain;
    }
}
