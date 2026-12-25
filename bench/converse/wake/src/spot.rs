//! Runs the spotter over a file, as one stream, in the pieces that a microphone delivers.

use std::{fs, path::Path};

use gruve_wake::{SAMPLE_RATE, Spotter};

use crate::{audio, models};

/// 32 ms.
const PIECE: usize = 512;

/// The seconds that this thread has kept a processor busy. Waiting for one does not count, so other
/// work on the machine does not make the spotter look slower.
fn read_busy_seconds() -> f64 {
    let times = fs::read_to_string("/proc/thread-self/schedstat").expect("the times of the thread");
    let nanoseconds: f64 = times.split(' ').next().unwrap().parse().expect("a time");
    nanoseconds / 1e9
}

/// The most memory that this program has had, in MB.
fn read_peak_memory() -> f64 {
    let status = fs::read_to_string("/proc/self/status").expect("the state of the program");
    let line = status
        .lines()
        .find(|line| line.starts_with("VmHWM:"))
        .expect("the peak memory");
    let kilobytes: f64 = line
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .expect("a size");
    // The kernel counts 1024 bytes as 1 kB.
    kilobytes * 1024.0 / 1e6
}

/// Prints each phrase and the sample at which it was noticed. At the end, what it cost.
pub fn print(models: &str, settings: &str, path: &str) {
    let (folder, model) = models::find(settings);
    let mut spotter = Spotter::load(&Path::new(models).join(folder), &model).expect("the model");

    let samples = audio::read(path);
    let before = read_busy_seconds();
    for (index, piece) in samples.chunks(PIECE).enumerate() {
        for spotted in spotter.hear((index * PIECE) as u64, piece) {
            println!("{}\t{}", spotted.phrase, spotted.noticed_at);
        }
    }

    let seconds = samples.len() as f64 / f64::from(SAMPLE_RATE);
    let share = (read_busy_seconds() - before) / seconds;
    println!(
        "#\tseconds\t{seconds:.1}\tshare of one thread\t{share:.5}\tMB at most\t{:.0}",
        read_peak_memory()
    );
}
