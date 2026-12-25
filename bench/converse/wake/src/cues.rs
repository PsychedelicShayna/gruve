//! Writes the cues of the default sound pack one after another, so that the spotter can listen
//! to them.

use std::fs;

use gruve_sound::{Cue, Pack};
use sherpa_onnx::LinearResampler;

const PAUSE: usize = 16_000 * 7 / 10;

/// Every cue as it is played, twice as loud, and eight times as loud, in 16-bit samples at
/// 16 kHz.
pub fn write(path: &str) {
    let pack = Pack::built_in();
    let mut samples: Vec<f32> = vec![0.0; PAUSE];

    for gain in [1.0, 2.0, 8.0] {
        for cue in Cue::ALL {
            let resampler = LinearResampler::create(gruve_sound::SAMPLE_RATE as i32, 16_000)
                .expect("a resampler");
            let sound = resampler.resample(pack.sound(cue), true);
            samples.extend(sound.iter().map(|sample| sample * gain));
            samples.extend([0.0; PAUSE]);
        }
    }

    let bytes: Vec<u8> = samples
        .iter()
        .flat_map(|sample| ((sample * 32_767.0) as i16).to_le_bytes())
        .collect();
    fs::write(path, bytes).unwrap_or_else(|error| panic!("{path}: {error}"));
}
