//! Finds the stretches with speech, in place of the listener, which this does not depend on.
//! Like it, this begins 100 ms early, ends a stretch after 750 ms of silence, and splits it
//! after 20 s.

use sherpa_onnx::{SileroVadModelConfig, VadModelConfig, VoiceActivityDetector};

use crate::audio;

const WINDOW: usize = 512;
const PADDING: i64 = 1_600;

/// Prints the first and the last sample of each stretch.
pub fn print(detector: &str, path: &str) {
    let config = VadModelConfig {
        silero_vad: SileroVadModelConfig {
            model: Some(detector.to_string()),
            threshold: 0.5,
            min_silence_duration: 0.75,
            min_speech_duration: 0.1,
            window_size: WINDOW as i32,
            max_speech_duration: 20.0,
        },
        ..Default::default()
    };
    let detector = VoiceActivityDetector::create(&config, 60.0).expect("the speech detector");
    let print_finished = || {
        while let Some(segment) = detector.front() {
            let begin = segment.start();
            let end = begin + i64::from(segment.n());
            println!("{}\t{end}", (begin - PADDING).max(0));
            detector.pop();
        }
    };

    for window in audio::read(path).as_chunks::<WINDOW>().0 {
        let samples: Vec<f32> = window
            .iter()
            .map(|sample| f32::from(*sample) / 32_768.0)
            .collect();
        detector.accept_waveform(&samples);
        print_finished();
    }
    detector.flush();
    print_finished();
}
