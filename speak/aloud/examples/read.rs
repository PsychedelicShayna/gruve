//! Reads a text with the local voice into a file, as fast as it would be heard, and prints what is
//! told meanwhile. No speaker is opened: read <gruve-phonon> <model folder> <file.wav> <text>

use std::sync::Arc;
use std::sync::mpsc::channel;
use std::thread;
use std::time::{Duration, Instant};

use gruve_aloud::{LocalVoice, Mouth};
use gruve_events::{Event, SpeechId};
use gruve_sound::{Output, Pack, SAMPLE_RATE, Sound, Tape};

const STEP: Duration = Duration::from_millis(10);

fn main() {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    let [program, model, file, text] = &arguments[..] else {
        panic!("expected: <gruve-phonon> <model folder> <file.wav> <text>");
    };

    let tape = Tape::default();
    let sound = Sound::open(&Pack::built_in(), Output::Memory(tape.clone())).unwrap();
    let voice = Box::new(LocalVoice::new(program.into(), model.into()));
    let (sender, told) = channel();
    let tell = move |_, event| sender.send(event).unwrap();
    let mut mouth = Mouth::new(Arc::new(sound), None, voice, tell);

    let begun = Instant::now();
    mouth.speak(1, SpeechId(1), text, false, 1);
    let mut is_over = false;
    while !is_over {
        thread::sleep(STEP);
        let behind =
            begun.elapsed().as_secs_f64() - tape.samples().len() as f64 / f64::from(SAMPLE_RATE);
        tape.advance(Duration::from_secs_f64(behind.max(0.0)));
        for event in told.try_iter() {
            println!("{:6.2} s  {event:?}", begun.elapsed().as_secs_f64());
            is_over |= matches!(event, Event::VoiceEnded { .. } | Event::VoiceFailed { .. });
        }
    }

    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: SAMPLE_RATE,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut wav = hound::WavWriter::create(file, spec).unwrap();
    for sample in tape.samples() {
        wav.write_sample(sample).unwrap();
    }
    wav.finalize().unwrap();
}
