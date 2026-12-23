//! The built-in pack has the agreed sounds at the agreed levels.

use std::f64::consts::PI;

use gruve_sound::{Cue, Pack, SAMPLE_RATE};

/// Length in ms and peak in dBTP of every cue.
const AGREED: [(&str, u32, f64); 24] = [
    ("engine.listening", 200, -25.0),
    ("engine.transcribing", 260, -25.4),
    ("engine.transcribed", 310, -24.4),
    ("engine.sent", 325, -24.2),
    ("engine.closed", 220, -25.3),
    ("engine.kept", 190, -31.2),
    ("engine.working", 40, -37.0),
    ("engine.raw", 150, -27.1),
    ("error.transcribe", 205, -22.7),
    ("error.send", 355, -22.5),
    ("error.action", 445, -22.1),
    ("error.engine", 495, -23.7),
    ("say.received", 340, -19.9),
    ("say.progress", 110, -24.8),
    ("say.yes", 270, -18.7),
    ("say.no", 360, -18.7),
    ("say.holding", 440, -19.5),
    ("say.needs_input", 570, -19.7),
    ("say.unclear", 500, -19.8),
    ("say.declined", 580, -19.1),
    ("say.failed", 560, -18.6),
    ("say.cancelled", 220, -19.6),
    ("say.complete", 660, -19.4),
    ("say.attention", 320, -25.2),
];

fn cue_named(name: &str) -> Cue {
    Cue::try_from(name.to_owned()).unwrap()
}

/// The height of the wave between samples, by plain sinc interpolation over a long stretch.
fn wave_at(samples: &[f32], position: f64) -> f64 {
    let nearest = position.round() as usize;
    let around = nearest.saturating_sub(400)..(nearest + 400).min(samples.len());
    around
        .map(|index| {
            let distance = PI * (position - index as f64);
            let weight = if distance.abs() < 1e-9 {
                1.0
            } else {
                distance.sin() / distance
            };
            weight * f64::from(samples[index])
        })
        .sum()
}

/// Looks 16 times between the samples wherever they come close to the maximum.
fn measure_peak_dbtp(samples: &[f32]) -> f64 {
    let highest_sample = samples
        .iter()
        .fold(0f32, |highest, sample| highest.max(sample.abs()));
    let highest = (0..samples.len())
        .filter(|&index| samples[index].abs() > 0.9 * highest_sample)
        .flat_map(|index| (-8..=8).map(move |sixteenth| index as f64 + f64::from(sixteenth) / 16.0))
        .map(|position| wave_at(samples, position).abs())
        .fold(0.0, f64::max);
    20.0 * highest.log10()
}

#[test]
fn every_cue_has_its_agreed_length_and_peak() {
    let pack = Pack::built_in();
    assert_eq!(pack.complaints(), [] as [&str; 0]);
    assert_eq!(AGREED.map(|(name, ..)| cue_named(name)), Cue::ALL);

    for (name, ms, peak) in AGREED {
        let samples = pack.sound(cue_named(name));
        assert_eq!(samples.len(), (ms * SAMPLE_RATE / 1000) as usize, "{name}");

        let measured = measure_peak_dbtp(samples);
        assert!(
            (measured - peak).abs() < 0.2,
            "{name} peaks at {measured:.2}, not {peak}"
        );
    }
}

#[test]
fn no_cue_starts_or_ends_with_a_click() {
    let pack = Pack::built_in();
    for cue in Cue::ALL {
        let samples = pack.sound(cue);
        let edges = [samples[0], *samples.last().unwrap()];
        assert!(
            edges.iter().all(|sample| sample.abs() < 1e-4),
            "{}: {edges:?}",
            cue.name()
        );
    }
}

#[test]
fn a_sound_never_belongs_to_two_cues() {
    let pack = Pack::built_in();
    for (index, first) in Cue::ALL.iter().enumerate() {
        for second in &Cue::ALL[index + 1..] {
            assert_ne!(pack.sound(*first), pack.sound(*second));
        }
    }
}
