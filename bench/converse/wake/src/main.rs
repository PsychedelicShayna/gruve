//! Measures the wake words on files. Each command reads files and prints lines with tabs in
//! between, so that the scripts beside it can count them.

mod audio;
mod confirm;
#[cfg(feature = "cues")]
mod cues;
mod models;
mod say;
mod segments;
mod spot;
mod transcribe;
mod witness;

use std::env;

const USAGE: &str = "usage:
  gruve-wake-bench segments DETECTOR AUDIO
  gruve-wake-bench spot MODELS SETTINGS AUDIO
  gruve-wake-bench confirm RECOGNISER LEAD-IN-MS EARLIER-MS AUDIO SEGMENTS HITS
  gruve-wake-bench transcribe RECOGNISER LEAD-IN-MS AUDIO SEGMENTS
  gruve-wake-bench witness RECOGNISER LEAD-IN-MS SCENES HITS
  gruve-wake-bench cues AUDIO
  gruve-wake-bench say KIND VOICE LIST FOLDER";

fn main() {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();

    match arguments.as_slice() {
        ["segments", detector, audio] => segments::print(detector, audio),
        ["spot", models, settings, audio] => spot::print(models, settings, audio),
        [
            "confirm",
            recogniser,
            lead_in,
            earlier,
            audio,
            segments,
            hits,
        ] => {
            confirm::print(recogniser, lead_in, earlier, audio, segments, hits);
        }
        ["transcribe", recogniser, lead_in, audio, segments] => {
            transcribe::print(recogniser, lead_in, audio, segments);
        }
        ["witness", recogniser, lead_in, scenes, hits] => {
            witness::print(recogniser, lead_in, scenes, hits);
        }
        #[cfg(feature = "cues")]
        ["cues", audio] => cues::write(audio),
        ["say", kind, voice, list, folder] => say::write(kind, voice, list, folder),
        _ => panic!("{USAGE}"),
    }
}
