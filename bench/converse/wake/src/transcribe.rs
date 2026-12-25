//! What the recogniser makes of every stretch with speech, as the listener would ask it.

use std::time::Instant;

use crate::{audio, confirm};

/// The listener waits for this much silence and passes it on as well.
const CLOSING: usize = 12_000;

/// Prints the first and the last sample of each stretch, the time it took in ms, and the text.
pub fn print(recogniser: &str, lead_in_ms: &str, path: &str, segments: &str) {
    let samples = audio::read(path);
    let mut recogniser = confirm::load(recogniser, lead_in_ms);

    for row in confirm::read_rows(segments) {
        let [begin, end] = [0, 1].map(|column| row[column].parse::<usize>().unwrap());
        let started = Instant::now();
        let text = recogniser
            .recognise(&samples[begin..(end + CLOSING).min(samples.len())])
            .unwrap_or_default();
        println!("{begin}\t{end}\t{}\t{text}", started.elapsed().as_millis());
    }
}
