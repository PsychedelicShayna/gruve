//! Measures the wake words on files. Each command reads files and prints lines with tabs in
//! between, so that the scripts beside it can count them.

mod audio;
#[cfg(feature = "cues")]
mod cues;
mod models;
mod say;
mod segments;
mod spot;

use std::env;

const USAGE: &str = "usage:
  gruve-wake-bench segments DETECTOR AUDIO
  gruve-wake-bench spot MODELS SETTINGS AUDIO
  gruve-wake-bench cues AUDIO
  gruve-wake-bench say KIND VOICE LIST FOLDER";

fn main() {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();

    match arguments.as_slice() {
        ["segments", detector, audio] => segments::print(detector, audio),
        ["spot", models, settings, audio] => spot::print(models, settings, audio),
        #[cfg(feature = "cues")]
        ["cues", audio] => cues::write(audio),
        ["say", kind, voice, list, folder] => say::write(kind, voice, list, folder),
        _ => panic!("{USAGE}"),
    }
}
