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
    let partials: Vec<&Partial> = tone
        .partials
        .iter()
        .filter(|partial| partial.ratio * tone.hertz < highest_hertz)
        .collect();
    let length = sample_count(ms);
    let attack = sample_count(tone.attack_ms);
    let release = sample_count(tone.release_ms);

    (0..length)
        .map(|index| {
            let time = index as f64 / f64::from(SAMPLE_RATE);
            let sum: f64 = partials
                .iter()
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

#[cfg(test)]
mod tests {
    use super::*;

    /// How much of a frequency there is between two times, by comparing with a sine and a cosine.
    fn strength(samples: &[f32], hertz: f64, from_ms: u32, to_ms: u32) -> f64 {
        let range = sample_count(from_ms)..sample_count(to_ms);
        let length = range.len() as f64;
        let (sine, cosine) = range.fold((0.0, 0.0), |(sine, cosine), index| {
            let angle = TAU * hertz * index as f64 / f64::from(SAMPLE_RATE);
            let sample = f64::from(samples[index]);
            (sine + sample * angle.sin(), cosine + sample * angle.cos())
        });
        2.0 * sine.hypot(cosine) / length
    }

    fn assert_close(actual: f64, expected: f64) {
        assert!(
            (actual / expected - 1.0).abs() < 0.05,
            "{actual} is not {expected}"
        );
    }

    #[test]
    fn glass_has_whole_overtones_and_is_held() {
        let note = Part::Note {
            hertz: 1000.0,
            ms: 200,
        };
        let samples = render_score(Voice::Glass, &[note]);
        let base = strength(&samples, 1000.0, 50, 150);

        assert_close(strength(&samples, 2000.0, 50, 150) / base, 0.16);
        assert_close(strength(&samples, 3000.0, 50, 150) / base, 0.04);
        // 100 ms later, with a decay of 1.2 times the length of the note.
        let later = strength(&samples, 1000.0, 130, 170);
        assert_close(
            later / strength(&samples, 1000.0, 30, 70),
            (-100f64 / 240.0).exp(),
        );
    }

    #[test]
    fn bell_has_uneven_overtones_that_fade_first() {
        let note = Part::Note {
            hertz: 1000.0,
            ms: 200,
        };
        let samples = render_score(Voice::Bell, &[note]);

        for (ratio, decay_ms) in [(1.0, 60.0_f64), (2.756, 30.0), (5.404, 18.0)] {
            let early = strength(&samples, 1000.0 * ratio, 10, 30);
            let late = strength(&samples, 1000.0 * ratio, 40, 60);
            assert_close(late / early, (-30.0 / decay_ms).exp());
        }
        assert!(strength(&samples, 2000.0, 10, 60) < 0.02);
    }

    #[test]
    fn buzz_flutters() {
        let samples = render_score(Voice::Glass, &[Part::Buzz { ms: 420 }]);
        // Whole periods of both the tone and the flutter fit into 200 ms.
        let part = |hertz| strength(&samples, hertz, 100, 300);

        for (overtone, amplitude) in [(3.0, 0.5), (5.0, 0.35), (7.0, 0.25), (9.0, 0.15)] {
            assert_close(part(BUZZ_HERTZ * overtone) / part(BUZZ_HERTZ), amplitude);
        }
        let flutter = part(BUZZ_HERTZ + BUZZ_FLUTTER_HERTZ);
        assert_close(flutter / part(BUZZ_HERTZ), 0.15 / 0.7);
    }

    #[test]
    fn a_partial_that_is_too_high_is_left_out() {
        let hertz = 7902.1;
        let samples = render_score(Voice::Bell, &[Part::Note { hertz, ms: 100 }]);
        let folded_back = f64::from(SAMPLE_RATE) - 5.404 * hertz;
        assert!(strength(&samples, folded_back, 5, 50) < 0.01);
    }
}
