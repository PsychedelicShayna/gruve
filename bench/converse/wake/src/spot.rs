//! Runs the spotter over a file, as one stream, in the pieces that a microphone delivers.

use std::{path::Path, time::Instant};

use gruve_wake::{SAMPLE_RATE, Spotter};

use crate::{audio, models};

/// 32 ms.
const PIECE: usize = 512;

/// Prints each phrase and the sample at which it was noticed, and at the end how long it took.
pub fn print(models: &str, settings: &str, path: &str) {
    let (folder, model) = models::find(settings);
    let mut spotter = Spotter::load(&Path::new(models).join(folder), &model).expect("the model");

    let samples = audio::read(path);
    let started = Instant::now();
    for (index, piece) in samples.chunks(PIECE).enumerate() {
        for spotted in spotter.hear((index * PIECE) as u64, piece) {
            println!("{}\t{}", spotted.phrase, spotted.noticed_at);
        }
    }

    let seconds = samples.len() as f64 / f64::from(SAMPLE_RATE);
    let share = started.elapsed().as_secs_f64() / seconds;
    println!("#\tseconds\t{seconds:.1}\tshare of one thread\t{share:.5}");
}
