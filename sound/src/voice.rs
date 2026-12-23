//! Synthesizes the parts of a score: held glass, struck bell, and the buzz of an error.

use std::f64::consts::{PI, TAU};

use serde::Deserialize;

use crate::SAMPLE_RATE;
use crate::score::Part;

const BUZZ_HERTZ: f64 = 220.0;
const BUZZ_FLUTTER_HERTZ: f64 = 35.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Voice {
    Glass,
    Bell,
}

/// One sine of a tone.
struct Partial {
    ratio: f64,
    amplitude: f64,
    /// Seconds until it has faded to 37%.
    decay: f64,
}

struct Tone {
    hertz: f64,
    partials: Vec<Partial>,
    attack_ms: u32,
    release_ms: u32,
}

fn sample_count(ms: u32) -> usize {
    (u64::from(ms) * u64::from(SAMPLE_RATE) / 1000) as usize
}

/// Partials given as (ratio, amplitude) that all decay alike.
fn held_partials(shape: &[(f64, f64)], decay: f64) -> Vec<Partial> {
    shape
        .iter()
        .map(|&(ratio, amplitude)| Partial {
            ratio,
            amplitude,
            decay,
        })
        .collect()
}

fn glass_tone(hertz: f64, ms: u32) -> Tone {
    let decay = 1.2 * f64::from(ms) / 1000.0;
    let partials = held_partials(&[(1.0, 1.0), (2.0, 0.16), (3.0, 0.04)], decay);
    Tone {
        hertz,
        partials,
        attack_ms: 4,
        release_ms: 18,
    }
}

fn bell_tone(hertz: f64) -> Tone {
    let partials = vec![
        Partial {
            ratio: 1.0,
            amplitude: 1.0,
            decay: 0.060,
        },
        Partial {
            ratio: 2.756,
            amplitude: 0.3,
            decay: 0.030,
        },
        Partial {
            ratio: 5.404,
            amplitude: 0.1,
            decay: 0.018,
        },
    ];
    Tone {
        hertz,
        partials,
        attack_ms: 3,
        release_ms: 20,
    }
}

fn buzz_tone() -> Tone {
    let shape = [
        (1.0, 1.0),
        (3.0, 0.5),
        (5.0, 0.35),
        (7.0, 0.25),
        (9.0, 0.15),
    ];
    let partials = held_partials(&shape, f64::INFINITY);
    Tone {
        hertz: BUZZ_HERTZ,
        partials,
        attack_ms: 5,
        release_ms: 20,
    }
}

/// Rises from 0 to 1 along half a cosine.
fn soft_ramp(position: usize, length: usize) -> f64 {
    if position >= length {
        return 1.0;
    }
    0.5 - 0.5 * (PI * position as f64 / length as f64).cos()
}

fn render_tone(tone: &Tone, ms: u32) -> Vec<f64> {
    // Anything higher would come back as a wrong, lower tone.
    let highest_hertz = f64::from(SAMPLE_RATE) / 2.0;
    let length = sample_count(ms);
    let attack = sample_count(tone.attack_ms);
    let release = sample_count(tone.release_ms);

    (0..length)
        .map(|index| {
            let time = index as f64 / f64::from(SAMPLE_RATE);
            let sum: f64 = tone
                .partials
                .iter()
                .filter(|partial| partial.ratio * tone.hertz < highest_hertz)
                .map(|partial| {
                    let wave = (TAU * partial.ratio * tone.hertz * time).sin();
                    partial.amplitude * wave * (-time / partial.decay).exp()
                })
                .sum();
            sum * soft_ramp(index, attack) * soft_ramp(length - 1 - index, release)
        })
        .collect()
}

fn add_flutter(samples: &mut [f64]) {
    for (index, sample) in samples.iter_mut().enumerate() {
        let time = index as f64 / f64::from(SAMPLE_RATE);
        let flutter = 0.5 + 0.5 * (TAU * BUZZ_FLUTTER_HERTZ * time).sin();
        *sample *= 1.0 - 0.6 * flutter;
    }
}

fn render_part(voice: Voice, part: Part) -> Vec<f64> {
    match (part, voice) {
        (Part::Gap { ms }, _) => vec![0.0; sample_count(ms)],
        (Part::Note { hertz, ms }, Voice::Glass) => render_tone(&glass_tone(hertz, ms), ms),
        (Part::Note { hertz, ms }, Voice::Bell) => render_tone(&bell_tone(hertz), ms),
        (Part::Buzz { ms }, _) => {
            let mut buzz = render_tone(&buzz_tone(), ms);
            add_flutter(&mut buzz);
            buzz
        }
    }
}

/// The level is whatever the partials add up to. The caller sets the peak.
pub fn render_score(voice: Voice, score: &[Part]) -> Vec<f32> {
    score
        .iter()
        .flat_map(|&part| render_part(voice, part))
        .map(|sample| sample as f32)
        .collect()
}
