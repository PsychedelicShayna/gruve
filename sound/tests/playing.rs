//! What is heard, and when, if several cues come at once.

use std::sync::mpsc::Receiver;
use std::time::Duration;

use gruve_sound::{Cue, Heard, Output, Pack, Played, SAMPLE_RATE, Sound, State, Tape};

const RECEIVED: Cue = Cue::Say(State::Received);
const CANCELLED: Cue = Cue::Say(State::Cancelled);
const PROGRESS: Cue = Cue::Say(State::Progress);

struct Room {
    sound: Sound,
    tape: Tape,
    played: Receiver<Played>,
}

fn open_room(pack: &Pack) -> Room {
    let tape = Tape::default();
    let sound = Sound::open(pack, Output::Memory(tape.clone())).unwrap();
    let played = sound.events();
    Room {
        sound,
        tape,
        played,
    }
}

fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

impl Room {
    fn play(&self, cues: &[Cue]) {
        cues.iter().for_each(|&cue| self.sound.cue(cue, 0, 0));
    }

    /// Lets time pass in blocks as long as those of a real speaker.
    fn wait(&self, length: Duration) {
        let block = Duration::from_micros(5000);
        for _ in 0..length.as_micros() / block.as_micros() {
            self.tape.advance(block);
        }
    }

    /// What was heard, without the millisecond of the limiter.
    fn samples(&self) -> Vec<f32> {
        self.tape.samples()[SAMPLE_RATE as usize / 1000..].to_vec()
    }

    /// Each cue heard, with start and end in ms.
    fn heard(&self) -> Vec<(Cue, u128, u128)> {
        self.played
            .try_iter()
            .map(|played| {
                let Heard::Cue { cue, .. } = played.what else {
                    panic!("nobody spoke");
                };
                // Everything comes out a millisecond later, because the limiter looks ahead.
                (
                    cue,
                    played.start.as_millis() - 1,
                    played.end.as_millis() - 1,
                )
            })
            .collect()
    }
}

/// The loudest sample between two times in ms.
fn loudest(samples: &[f32], from: usize, to: usize) -> f32 {
    let at = |ms: usize| ms * SAMPLE_RATE as usize / 1000;
    samples[at(from)..at(to)]
        .iter()
        .fold(0.0, |loudest, sample| loudest.max(sample.abs()))
}

#[test]
fn a_cue_is_heard_exactly_as_the_pack_has_it() {
    let pack = Pack::built_in();
    let room = open_room(&pack);
    room.play(&[Cue::Listening]);
    room.wait(ms(300));

    let expected = pack.sound(Cue::Listening);
    let samples = room.samples();
    assert_eq!(samples[..expected.len()], **expected);
    assert!(
        samples[expected.len()..]
            .iter()
            .all(|&sample| sample == 0.0)
    );
    assert_eq!(room.heard(), [(Cue::Listening, 0, 200)]);
}

#[test]
fn trim_changes_the_level() {
    let pack = Pack::built_in();
    let room = open_room(&pack);
    room.sound.cue(Cue::Sent, -6, 0);
    room.wait(ms(400));

    let ratio = loudest(&room.samples(), 0, 325) / loudest(pack.sound(Cue::Sent), 0, 325);
    assert!((ratio - 0.501).abs() < 0.001, "{ratio}");
}

#[test]
fn cues_wait_for_each_other_with_a_pause_and_the_engine_goes_first() {
    let room = open_room(&Pack::built_in());
    room.play(&[RECEIVED, Cue::Sent, Cue::Closed]);
    room.wait(ms(2000));

    let expected = [
        (Cue::Sent, 0, 325),
        (Cue::Closed, 445, 665),
        (RECEIVED, 785, 1125),
    ];
    assert_eq!(room.heard(), expected);
    assert_eq!(loudest(&room.samples(), 326, 444), 0.0);
}

#[test]
fn the_pause_also_holds_for_a_cue_that_comes_later() {
    let room = open_room(&Pack::built_in());
    room.play(&[Cue::Listening]);
    room.wait(ms(250));
    room.play(&[Cue::Sent]);
    room.wait(ms(1000));

    assert_eq!(
        room.heard(),
        [(Cue::Listening, 0, 200), (Cue::Sent, 320, 645)]
    );
}

#[test]
fn a_passing_remark_is_dropped_after_waiting_too_long() {
    let room = open_room(&Pack::built_in());
    // The four errors take more than 1.5 s together.
    let errors = [
        Cue::ErrorEngine,
        Cue::ErrorAction,
        Cue::ErrorSend,
        Cue::ErrorTranscribe,
    ];
    room.play(&errors);
    room.play(&[Cue::Transcribing, Cue::Working, PROGRESS, RECEIVED]);
    room.wait(ms(4000));

    let heard: Vec<Cue> = room.heard().into_iter().map(|(cue, ..)| cue).collect();
    assert_eq!(heard, [errors.as_slice(), &[RECEIVED]].concat());
}

#[test]
fn recognising_is_not_announced_once_the_text_is_there() {
    // Without clean-up, the text is delivered at once.
    for (cue, end) in [(Cue::Transcribed, 630), (Cue::Sent, 645)] {
        let room = open_room(&Pack::built_in());
        room.play(&[Cue::Listening, Cue::Transcribing, cue]);
        room.wait(ms(1000));
        assert_eq!(room.heard(), [(Cue::Listening, 0, 200), (cue, 320, end)]);
    }
}

#[test]
fn stop_fades_out_and_forgets_what_waits() {
    let pack = Pack::built_in();
    let room = open_room(&pack);
    room.play(&[Cue::Transcribing, Cue::Sent, RECEIVED]);
    room.wait(ms(100));
    room.sound.stop(0);
    room.wait(ms(1000));

    // The interrupted cue is not reported, because it was not heard to its end.
    assert_eq!(room.heard(), [(CANCELLED, 110, 360)]);

    // Fading, not cut: the steps between samples get no larger than they were before.
    let samples = room.samples();
    let largest_step = |from: usize, to: usize| {
        samples[from * 48..to * 48]
            .windows(2)
            .fold(0f32, |largest, pair| largest.max((pair[1] - pair[0]).abs()))
    };
    assert!(largest_step(99, 111) <= 1.05 * largest_step(50, 99));
}

#[test]
fn stop_in_silence_is_confirmed_at_once() {
    let room = open_room(&Pack::built_in());
    room.sound.stop(0);
    room.wait(ms(300));
    assert_eq!(room.heard(), [(CANCELLED, 0, 250)]);
}

#[test]
fn a_silent_cue_ends_at_once_and_delays_nothing() {
    let folder = tempfile::TempDir::new().unwrap();
    let text = "format = 1\nname = \"Mine\"\nextends = \"default\"\n\
                [cue.\"engine.listening\"]\nsilent = true";
    std::fs::write(folder.path().join("pack.toml"), text).unwrap();

    let room = open_room(&Pack::load(folder.path()).unwrap());
    room.play(&[Cue::Listening, Cue::Sent]);
    room.wait(ms(500));
    assert_eq!(room.heard(), [(Cue::Listening, 0, 0), (Cue::Sent, 0, 325)]);
}

#[test]
fn a_cue_is_reported_as_soon_as_its_last_sample_is_out() {
    let room = open_room(&Pack::built_in());
    room.play(&[Cue::Listening]);
    room.wait(ms(200));
    room.sound.stop(0);
    room.wait(ms(300));
    assert_eq!(
        room.heard(),
        [(Cue::Listening, 0, 200), (CANCELLED, 200, 450)]
    );
}

#[test]
fn a_cue_is_not_reported_before_its_last_sample_is_on_the_tape() {
    let room = open_room(&Pack::built_in());
    room.play(&[Cue::Listening]);
    room.wait(ms(200));
    assert_eq!(room.heard(), []);
    room.tape.advance(ms(1));
    assert_eq!(room.heard(), [(Cue::Listening, 0, 200)]);
}

#[test]
fn stop_works_even_if_nothing_was_taken_for_a_long_time() {
    let room = open_room(&Pack::built_in());
    room.play(&[Cue::Sent; 100]);
    room.sound.stop(0);
    room.wait(ms(1000));
    assert_eq!(room.heard(), [(CANCELLED, 0, 250)]);
}

#[test]
fn a_report_says_which_request_it_answers() {
    let room = open_room(&Pack::built_in());
    room.sound.cue(Cue::Closed, 0, 7);
    room.sound.cue(Cue::Closed, 0, 8);
    room.wait(ms(400));
    room.sound.stop(9);
    room.wait(ms(400));

    // The second one was interrupted.
    let heard: Vec<Heard> = room.played.try_iter().map(|played| played.what).collect();
    let answer = |cue, asked_by| Heard::Cue { cue, asked_by };
    assert_eq!(heard, [answer(Cue::Closed, 7), answer(CANCELLED, 9)]);
}

#[test]
fn no_report_is_lost_however_long_the_tape_runs_at_once() {
    let room = open_room(&Pack::built_in());
    room.sound.cue(Cue::Kept, 0, 0);
    room.wait(ms(5));
    for asked_by in 1..=64 {
        room.sound.cue(Cue::Kept, 0, asked_by);
    }
    room.tape.advance(ms(30_000));

    let expected = (0..=64).map(|asked_by| Heard::Cue {
        cue: Cue::Kept,
        asked_by,
    });
    assert!(
        room.played
            .try_iter()
            .map(|played| played.what)
            .eq(expected)
    );
}
