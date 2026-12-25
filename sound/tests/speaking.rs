//! What is heard when speech and cues meet.

use std::f32::consts::TAU;
use std::sync::mpsc::Receiver;
use std::thread;
use std::time::Duration;

use gruve_sound::{Cue, Heard, Output, Pack, Played, SAMPLE_RATE, Sound, SpeechId, State, Tape};

const RECEIVED: Cue = Cue::Say(State::Received);
const CANCELLED: Cue = Cue::Say(State::Cancelled);
const SPEECH: SpeechId = SpeechId(1);
/// Everything comes out this much later, because the limiter looks ahead.
const LIMITER_MS: u64 = 1;
/// Speech at this level stays below the limiter.
const LEVEL: f32 = 0.3;

struct Room {
    sound: Sound,
    tape: Tape,
    played: Receiver<Played>,
}

fn open_room() -> Room {
    let tape = Tape::default();
    let sound = Sound::open(&Pack::built_in(), Output::Memory(tape.clone())).unwrap();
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

/// A steady tone in place of a voice, so that every change of level shows.
fn tone(length_ms: u32) -> Vec<f32> {
    (0..length_ms * SAMPLE_RATE / 1000)
        .map(|index| LEVEL * (TAU * 200.0 * index as f32 / SAMPLE_RATE as f32).sin())
        .collect()
}

impl Room {
    /// One sentence for each length in ms.
    fn say(&self, id: SpeechId, sentences_ms: &[u32]) {
        let mut feed = self.sound.speech(id, SAMPLE_RATE);
        for &length in sentences_ms {
            assert!(feed.push(&tone(length)));
            assert!(feed.end_sentence());
        }
        feed.end();
    }

    fn cue(&self, cue: Cue) {
        self.sound.cue(cue, 0, 0);
    }

    fn wait(&self, length: Duration) {
        let block = Duration::from_micros(5000);
        for _ in 0..length.as_micros() / block.as_micros() {
            self.tape.advance(block);
        }
    }

    /// Everything heard, with start and end in ms.
    fn heard(&self) -> Vec<(Heard, u64, u64)> {
        self.played
            .try_iter()
            .map(|played| {
                // Rounded, because each mark in the speech takes one sample.
                let [start, end] = [played.start, played.end]
                    .map(|at| (at.as_secs_f64() * 1000.0).round() as u64 - LIMITER_MS);
                (played.what, start, end)
            })
            .collect()
    }

    /// How loud the tone of the speech is around this time, relative to its full level.
    fn speech_level(&self, at_ms: u64) -> f32 {
        let samples = self.tape.samples();
        let per_ms = SAMPLE_RATE as usize / 1000;
        // Whole periods of the tone. The cues have hardly anything so low.
        let from = (at_ms + LIMITER_MS) as usize * per_ms - 5 * per_ms;
        let (mut sine, mut cosine) = (0.0, 0.0);
        for (index, sample) in samples[from..from + 10 * per_ms].iter().enumerate() {
            let angle = TAU * 200.0 * index as f32 / SAMPLE_RATE as f32;
            sine += sample * angle.sin();
            cosine += sample * angle.cos();
        }
        f32::hypot(sine, cosine) / (5 * per_ms) as f32 / LEVEL
    }

    fn assert_speech_level(&self, at_ms: u64, expected: f32) {
        let level = self.speech_level(at_ms);
        assert!(
            (level - expected).abs() < 0.03,
            "{level} instead of {expected} at {at_ms} ms"
        );
    }
}

fn cue(cue: Cue) -> Heard {
    Heard::Cue { cue, asked_by: 0 }
}

#[test]
fn speech_is_heard_unchanged_and_reported_at_its_end() {
    let room = open_room();
    let mut feed = room.sound.speech(SPEECH, SAMPLE_RATE);
    let progress = feed.progress();
    assert!(feed.push(&tone(500)));
    feed.end();
    room.wait(ms(300));
    assert_eq!(progress.sent(), ms(300));
    assert_eq!(room.heard(), []);

    room.wait(ms(300));
    assert_eq!(progress.sent(), ms(500));
    assert_eq!(room.heard(), [(Heard::Speech(SPEECH), 0, 500)]);
    let samples = room.tape.samples();
    let largest_difference = samples[48..]
        .iter()
        .zip(tone(500))
        .fold(0.0, |largest, (heard, said)| {
            f32::max(largest, (heard - said).abs())
        });
    assert!(largest_difference < 1e-6, "{largest_difference}");
}

#[test]
fn an_engine_cue_plays_at_once_over_quieter_speech() {
    let room = open_room();
    room.say(SPEECH, &[1000]);
    room.wait(ms(300));
    room.cue(Cue::Kept);
    room.wait(ms(900));

    // 70 + 50 + 70 ms long
    assert_eq!(room.heard()[0], (cue(Cue::Kept), 300, 490));
    room.assert_speech_level(290, 1.0);
    room.assert_speech_level(310, 0.625);
    room.assert_speech_level(330, 0.251);
    room.assert_speech_level(480, 0.251);
    room.assert_speech_level(565, 0.625);
    room.assert_speech_level(650, 1.0);
}

#[test]
fn a_cue_of_the_assistant_waits_for_the_end_of_the_sentence() {
    let room = open_room();
    room.say(SPEECH, &[800, 800]);
    room.wait(ms(300));
    room.cue(RECEIVED);
    room.wait(ms(1500));

    assert_eq!(room.heard()[0], (cue(RECEIVED), 800, 1140));
    room.assert_speech_level(790, 1.0);
    room.assert_speech_level(900, 0.251);
}

#[test]
fn a_cue_of_the_assistant_does_not_wait_for_a_long_sentence() {
    let room = open_room();
    room.say(SPEECH, &[4000]);
    room.wait(ms(300));
    room.cue(RECEIVED);
    room.wait(ms(2500));
    assert_eq!(room.heard(), [(cue(RECEIVED), 1800, 2140)]);
}

#[test]
fn speech_that_is_ready_during_a_cue_starts_after_a_pause() {
    let room = open_room();
    room.cue(Cue::Listening);
    room.wait(ms(100));
    room.say(SPEECH, &[400]);
    room.wait(ms(900));
    assert_eq!(
        room.heard(),
        [
            (cue(Cue::Listening), 0, 200),
            (Heard::Speech(SPEECH), 320, 720)
        ]
    );
}

#[test]
fn waking_ends_all_speech_before_the_cue() {
    let room = open_room();
    room.say(SPEECH, &[2000]);
    room.say(SpeechId(2), &[2000]);
    room.wait(ms(300));
    room.cue(Cue::Listening);
    room.wait(ms(1000));

    // Speech that is cut off is not reported.
    assert_eq!(room.heard(), [(cue(Cue::Listening), 330, 530)]);
    room.assert_speech_level(315, 0.5);
    room.assert_speech_level(800, 0.0);
}

#[test]
fn stop_ends_speech_and_whatever_was_to_follow() {
    let room = open_room();
    room.say(SPEECH, &[2000]);
    room.say(SpeechId(2), &[2000]);
    room.wait(ms(300));
    room.sound.stop(0);
    room.wait(ms(1000));
    assert_eq!(room.heard(), [(cue(CANCELLED), 310, 560)]);
    room.assert_speech_level(800, 0.0);
}

#[test]
fn speeches_follow_each_other() {
    let room = open_room();
    room.say(SPEECH, &[300]);
    room.say(SpeechId(2), &[300]);
    room.wait(ms(1000));
    assert_eq!(
        room.heard(),
        [
            (Heard::Speech(SPEECH), 0, 300),
            (Heard::Speech(SpeechId(2)), 300, 600)
        ]
    );
}

#[test]
fn a_voice_learns_that_nobody_hears_it_any_more() {
    let room = open_room();
    let mut feed = room.sound.speech(SPEECH, SAMPLE_RATE);
    assert!(feed.push(&tone(100)));
    room.wait(ms(50));
    room.sound.fade_speech(SPEECH, 30);
    room.wait(ms(100));
    assert!(!feed.push(&tone(100)));
}

#[test]
fn a_voice_that_fails_does_not_block_the_next() {
    let room = open_room();
    let mut feed = room.sound.speech(SPEECH, SAMPLE_RATE);
    assert!(feed.push(&tone(100)));
    drop(feed);
    drop(room.sound.speech(SpeechId(2), SAMPLE_RATE));
    room.say(SpeechId(3), &[200]);
    room.wait(ms(1000));

    // Only complete speech is reported.
    let heard: Vec<Heard> = room.heard().into_iter().map(|(what, ..)| what).collect();
    assert_eq!(heard, [Heard::Speech(SpeechId(3))]);
}

#[test]
fn a_voice_of_another_rate_keeps_its_length() {
    let room = open_room();
    let mut feed = room.sound.speech(SPEECH, 22_050);
    let samples: Vec<f32> = (0..22_050)
        .map(|index| LEVEL * (TAU * 200.0 * index as f32 / 22_050.0).sin())
        .collect();
    for part in samples.chunks(1000) {
        assert!(feed.push(part));
    }
    feed.end();
    room.wait(ms(1200));
    assert_eq!(room.heard(), [(Heard::Speech(SPEECH), 0, 1000)]);
    room.assert_speech_level(500, 1.0);
}

#[test]
fn speech_after_a_cue_that_ended_the_last_one_has_its_full_level() {
    let room = open_room();
    room.say(SPEECH, &[300]);
    room.say(SpeechId(2), &[500]);
    room.wait(ms(200));
    room.cue(Cue::Transcribing);
    room.wait(ms(1000));

    // The cue lasts from 200 to 460 ms.
    assert_eq!(room.heard()[2], (Heard::Speech(SpeechId(2)), 580, 1080));
    room.assert_speech_level(590, 1.0);
}

#[test]
fn a_sentence_is_heard_to_its_end_while_the_voice_prepares_the_next() {
    for rate in [SAMPLE_RATE, 24_000] {
        let room = open_room();
        let mut feed = room.sound.speech(SPEECH, rate);
        let steady = vec![LEVEL; rate as usize / 10];
        assert!(feed.push(&steady));
        assert!(feed.end_sentence());
        room.wait(ms(5));
        room.cue(RECEIVED);
        room.wait(ms(500));

        let samples = room.tape.samples();
        // Conversion rounds off the edge, so its last half millisecond is left out.
        let end = (100 + 1) * 48 - if rate == SAMPLE_RATE { 0 } else { 24 };
        let last_ms = &samples[end - 48..end];
        assert!(last_ms.iter().all(|sample| *sample > 0.8 * LEVEL));
        assert_eq!(room.heard(), [(cue(RECEIVED), 100, 440)]);
    }
}

#[test]
fn stop_is_quick_even_while_speech_fades() {
    let room = open_room();
    room.say(SPEECH, &[2000]);
    room.wait(ms(300));
    room.sound.fade_speech(SPEECH, 1000);
    room.wait(ms(5));
    room.sound.stop(0);
    room.wait(ms(500));

    let (what, start, _) = room.heard()[0];
    assert_eq!(what, cue(CANCELLED));
    assert!((305..=315).contains(&start), "{start}");
}

#[test]
fn a_fade_of_no_length_is_silence_at_once() {
    let room = open_room();
    room.say(SPEECH, &[2000]);
    room.wait(ms(300));
    room.sound.fade_speech(SPEECH, 0);
    room.wait(ms(100));
    let samples = room.tape.samples();
    assert!(
        samples[(300 + 1) * 48..]
            .iter()
            .all(|&sample| sample == 0.0)
    );
}

#[test]
fn a_fade_arrives_even_if_the_speaker_takes_no_orders() {
    let room = open_room();
    room.say(SPEECH, &[2000]);
    room.wait(ms(300));
    for _ in 0..100 {
        room.cue(RECEIVED);
    }
    room.sound.fade_speech(SPEECH, 30);
    room.wait(ms(3000));
    let heard = room.heard().into_iter();
    assert!(
        heard
            .clone()
            .all(|(what, ..)| what != Heard::Speech(SPEECH))
    );
}

#[test]
fn whoever_follows_a_speech_learns_that_it_is_over() {
    let room = open_room();
    let ended = room.sound.speech(SPEECH, SAMPLE_RATE).progress();
    let mut feed = room.sound.speech(SpeechId(2), SAMPLE_RATE);
    let faded = feed.progress();
    assert!(feed.push(&tone(1000)));
    room.wait(ms(100));
    assert!(ended.is_over() && !faded.is_over());
    room.sound.fade_speech(SpeechId(2), 30);
    room.wait(ms(100));
    assert!(faded.is_over());

    let waiting = room.sound.speech(SpeechId(3), SAMPLE_RATE);
    let lost = waiting.progress();
    assert!(!lost.is_over());
    drop(room.tape);
    assert!(lost.is_over());
}

#[test]
fn a_voice_need_not_wait_for_a_speaker_that_takes_nothing() {
    let room = open_room();
    let mut feed = room.sound.speech(SPEECH, SAMPLE_RATE);
    // Longer than what a voice may be ahead.
    let voice = thread::spawn(move || feed.push(&tone(11_000)));
    room.wait(ms(100));
    room.sound.fade_speech(SPEECH, 30);
    // The fade begins, and then the speaker stands still.
    room.wait(ms(10));
    assert!(!voice.join().unwrap());

    let mut feed = room.sound.speech(SpeechId(2), SAMPLE_RATE);
    room.sound.fade_speech(SpeechId(2), 30);
    // The fade needs something to fade.
    assert!(feed.push(&tone(20)));
    assert!(!feed.push(&tone(20)));
}

#[test]
fn whoever_follows_a_speech_learns_that_its_end_will_be_reported() {
    let room = open_room();
    let mut feed = room.sound.speech(SPEECH, SAMPLE_RATE);
    let progress = feed.progress();
    assert!(feed.push(&tone(100)));
    feed.end();
    assert!(!progress.will_be_reported());
    room.tape.advance(Duration::from_micros(100_500));
    assert!(progress.is_over() && progress.will_be_reported());
    assert_eq!(room.heard(), []);
    room.wait(ms(5));
    assert_eq!(room.heard(), [(Heard::Speech(SPEECH), 0, 100)]);
    drop(room.tape);
    assert!(!progress.will_be_reported());

    let room = open_room();
    let mut feed = room.sound.speech(SPEECH, SAMPLE_RATE);
    let progress = feed.progress();
    assert!(feed.push(&tone(100)));
    feed.end();
    // The speech ends before the fade does.
    room.wait(ms(90));
    room.sound.fade_speech(SPEECH, 30);
    room.wait(ms(100));
    assert!(progress.is_over() && !progress.will_be_reported());
}

#[test]
fn a_cancelled_voice_learns_it_from_its_first_short_push() {
    let room = open_room();
    let mut feed = room.sound.speech(SPEECH, SAMPLE_RATE);
    room.sound.stop(0);
    room.wait(ms(100));
    assert!(!feed.push(&[0.0; 3]));
}

#[test]
fn a_report_has_the_time_of_the_last_sample_even_if_the_voice_ends_later() {
    let room = open_room();
    let mut feed = room.sound.speech(SPEECH, SAMPLE_RATE);
    assert!(feed.push(&tone(100)));
    assert!(feed.end_sentence());
    room.wait(ms(500));
    feed.end();
    room.wait(ms(10));
    assert_eq!(room.heard(), [(Heard::Speech(SPEECH), 0, 100)]);
}

#[test]
fn speech_that_is_cancelled_before_it_begins_makes_no_sound() {
    let room = open_room();
    let mut feed = room.sound.speech(SPEECH, SAMPLE_RATE);
    let progress = feed.progress();
    assert!(feed.push(&[LEVEL; 1000]));
    room.sound.fade_speech(SPEECH, 30);
    room.wait(ms(100));
    assert!(room.tape.samples().iter().all(|&sample| sample == 0.0));
    assert_eq!(progress.sent(), Duration::ZERO);
}

#[test]
fn only_eight_speeches_are_admitted_at_once() {
    let room = open_room();
    let mut feeds: Vec<_> = (0..9)
        .map(|id| room.sound.speech(SpeechId(id), SAMPLE_RATE))
        .collect();
    let mut ninth = feeds.pop().unwrap();
    assert!(!ninth.push(&tone(10)));
    assert!(feeds.iter_mut().all(|feed| feed.push(&tone(10))));
    drop((feeds, ninth));

    // Once they are over, there is room again.
    room.wait(ms(200));
    assert!(room.sound.speech(SPEECH, SAMPLE_RATE).push(&tone(10)));
}

#[test]
fn a_voice_that_says_nothing_is_not_reported() {
    let room = open_room();
    for has_sentence in [false, true] {
        let mut feed = room.sound.speech(SPEECH, SAMPLE_RATE);
        let progress = feed.progress();
        assert!(!has_sentence || feed.end_sentence());
        feed.end();
        room.wait(ms(100));
        assert_eq!(room.heard(), []);
        assert!(progress.is_over() && !progress.will_be_reported());
    }

    // An empty sentence at the beginning is not the beginning.
    let mut feed = room.sound.speech(SPEECH, SAMPLE_RATE);
    assert!(feed.end_sentence());
    room.wait(ms(100));
    assert!(feed.push(&tone(100)));
    feed.end();
    room.wait(ms(200));
    assert_eq!(room.heard(), [(Heard::Speech(SPEECH), 300, 400)]);
}

#[test]
fn a_voice_learns_that_the_output_is_gone_even_if_it_was_never_heard() {
    let Room { sound, tape, .. } = open_room();
    let mut feed = sound.speech(SPEECH, SAMPLE_RATE);
    drop(tape);
    assert!(!feed.push(&tone(10)));
}

#[test]
#[should_panic(expected = "unusual sample rate")]
fn a_voice_must_have_a_usual_sample_rate() {
    open_room().sound.speech(SPEECH, 0);
}

#[test]
fn a_feed_knows_where_the_next_sentence_begins() {
    let room = open_room();
    let mut feed = room.sound.speech(SPEECH, 24_000);
    let progress = feed.progress();
    assert_eq!(feed.given(), Duration::ZERO);

    // The last samples still wait for what may follow.
    assert!(feed.push(&[LEVEL; 2_400]));
    assert!(feed.given() < ms(100));
    assert!(feed.end_sentence());
    assert_eq!(feed.given(), ms(100));

    assert!(feed.push(&[LEVEL; 2_400]));
    feed.end();
    room.tape.advance(ms(500));
    assert_eq!(progress.sent(), ms(200));
}
