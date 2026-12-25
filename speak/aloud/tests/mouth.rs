//! What is told while a text is read aloud, against what was heard.

use std::cell::RefCell;
use std::f32::consts::TAU;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Barrier, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use gruve_aloud::{Mouth, Voice};
use gruve_events::{Cue, Event, Problem, SpeechId};
use gruve_sound::{Output, Pack, SAMPLE_RATE, Sound, Tape};

const SPEECH: SpeechId = SpeechId(7);
const RATE: u32 = 24_000;
const TEXT: &str = "One. Two. Three.";
/// So long nothing may be told that is not expected.
const LOOK: Duration = Duration::from_millis(60);
/// Enough for a computer that is busy with a hundred other things.
const PATIENCE: Duration = Duration::from_secs(60);

/// A tone for every sentence, and a record of what it was asked for.
#[derive(Clone)]
struct Tone {
    ms: u32,
    fails_at: Option<&'static str>,
    is_silent_at: Option<&'static str>,
    said: Arc<Mutex<Vec<String>>>,
    /// So much of it has gone out.
    given: Arc<Mutex<Duration>>,
}

impl Tone {
    fn new(ms: u32) -> Tone {
        Tone {
            ms,
            fails_at: None,
            is_silent_at: None,
            said: Arc::default(),
            given: Arc::default(),
        }
    }

    fn failing_at(sentence: &'static str) -> Tone {
        Tone {
            fails_at: Some(sentence),
            ..Tone::new(500)
        }
    }

    fn list_said(&self) -> Vec<String> {
        self.said.lock().unwrap().clone()
    }
}

impl Voice for Tone {
    fn rate(&self) -> u32 {
        RATE
    }

    fn say(&mut self, sentence: &str, sink: &mut dyn FnMut(&[f32]) -> bool) -> Result<(), Problem> {
        if self.fails_at == Some(sentence) {
            return Err(Problem::Network);
        }
        self.said.lock().unwrap().push(sentence.to_owned());
        if self.is_silent_at == Some(sentence) {
            return Ok(());
        }
        let samples = 0..self.ms * RATE / 1000;
        let tone = samples.map(|it| 0.3 * (TAU * 200.0 * it as f32 / RATE as f32).sin());
        let tone: Vec<_> = tone.collect();
        for part in tone.chunks(1000) {
            if !sink(part) {
                self.said.lock().unwrap().push("interrupted".to_owned());
                break;
            }
            let length = part.len() as f64 / f64::from(RATE);
            *self.given.lock().unwrap() += Duration::from_secs_f64(length);
        }
        Ok(())
    }
}

/// Says nothing before somebody else is there too.
#[derive(Clone)]
struct Slow(Arc<Barrier>);

impl Voice for Slow {
    fn rate(&self) -> u32 {
        RATE
    }

    fn say(&mut self, sentence: &str, sink: &mut dyn FnMut(&[f32]) -> bool) -> Result<(), Problem> {
        self.0.wait();
        Tone::new(100).say(sentence, sink)
    }
}

/// Begins the first sentence only when somebody else is there too.
struct Held {
    gate: Option<Arc<Barrier>>,
    tone: Tone,
}

impl Voice for Held {
    fn rate(&self) -> u32 {
        RATE
    }

    fn say(&mut self, sentence: &str, sink: &mut dyn FnMut(&[f32]) -> bool) -> Result<(), Problem> {
        if let Some(gate) = self.gate.take() {
            gate.wait();
        }
        self.tone.say(sentence, sink)
    }
}

struct Room {
    sound: Arc<Sound>,
    mouth: Mouth,
    tape: Option<Tape>,
    told: Receiver<(u64, Event)>,
    last: RefCell<Option<Event>>,
}

fn open_room(usual: &Tone, local: &Tone) -> Room {
    let tape = Tape::default();
    let sound = Sound::open(&Pack::built_in(), Output::Memory(tape.clone())).unwrap();
    let sound = Arc::new(sound);
    let (sender, told) = channel();
    let tell = move |asked_by, event| sender.send((asked_by, event)).unwrap();
    let usual = Some(Box::new(usual.clone()) as Box<dyn Voice>);
    let local = Box::new(local.clone());
    Room {
        mouth: Mouth::new(sound.clone(), usual, local, tell),
        sound,
        tape: Some(tape),
        told,
        last: RefCell::default(),
    }
}

fn open_quiet_room(usual: &Tone) -> Room {
    open_room(usual, &Tone::new(500))
}

fn first() -> Event {
    Event::VoiceFirst { speech: SPEECH }
}

fn sentence(index: u16, of: u16) -> Event {
    let speech = SPEECH;
    Event::VoiceSentence { speech, index, of }
}

fn ended() -> Event {
    Event::VoiceEnded { speech: SPEECH }
}

fn failed(problem: Problem) -> Event {
    let speech = SPEECH;
    Event::VoiceFailed { speech, problem }
}

impl Room {
    fn speak(&mut self, text: &str) {
        self.mouth.speak(1, SPEECH, text, false, 1);
    }

    fn hear(&self, ms: u64) {
        let tape = self.tape.as_ref().unwrap();
        tape.advance(Duration::from_millis(ms));
    }

    /// Plays on until so many events were told. A sentence that is told again counts once, because on
    /// a busy computer every one can take long.
    fn hear_until_told(&self, count: usize) -> Vec<(u64, Event)> {
        let begun = Instant::now();
        let mut events: Vec<(u64, Event)> = Vec::new();
        while events.len() < count {
            assert!(begun.elapsed() < PATIENCE, "only {events:?}");
            match self.told.recv_timeout(Duration::from_millis(5)) {
                Ok(event) if events.last() == Some(&event) => {}
                Ok(event) => events.push(event),
                Err(RecvTimeoutError::Timeout) => self.hear(20),
                Err(error) => panic!("{error}"),
            }
        }
        events
    }

    /// Waits for exactly these, while nothing more is heard. On a busy computer the sentence that was
    /// told last can come once more.
    fn expect(&self, events: &[Event]) {
        let mut events = events.iter();
        let mut next = events.next();
        while let Some(expected) = next {
            let (_, told) = self.told.recv_timeout(PATIENCE).unwrap();
            if told != *expected && self.is_told_again(&told) {
                continue;
            }
            assert_eq!(told, *expected);
            self.last.replace(Some(told));
            next = events.next();
        }
        thread::sleep(LOOK);
        let mut more = self.told.try_iter().map(|(_, it)| it);
        assert_eq!(more.find(|it| !self.is_told_again(it)), None);
    }

    fn is_told_again(&self, told: &Event) -> bool {
        let is_sentence = matches!(told, Event::VoiceSentence { .. });
        is_sentence && self.last.borrow().as_ref() == Some(told)
    }

    /// Lets the voice give this much. Nothing is heard meanwhile.
    fn wait_for(&self, voice: &Tone, ms: u64) {
        let is_there = || *voice.given.lock().unwrap() >= Duration::from_millis(ms);
        wait_until(is_there);
        thread::sleep(LOOK);
    }

    fn is_silent_after(&self, ms: u64) -> bool {
        let samples = self.tape.as_ref().unwrap().samples();
        let begin = ms as usize * SAMPLE_RATE as usize / 1000;
        samples[begin..].iter().all(|it| it.abs() < 1e-4)
    }
}

fn wait_until(is_done: impl Fn() -> bool) {
    let begun = Instant::now();
    while !is_done() {
        assert!(begun.elapsed() < PATIENCE);
        thread::sleep(Duration::from_millis(5));
    }
}

fn events(told: Vec<(u64, Event)>) -> Vec<Event> {
    told.into_iter().map(|(_, event)| event).collect()
}

#[test]
fn it_tells_what_is_heard_and_not_what_is_synthesized() {
    let voice = Tone::new(500);
    let mut room = open_quiet_room(&voice);
    room.speak(TEXT);
    room.wait_for(&voice, 1500);
    room.expect(&[]);

    room.hear(100);
    room.expect(&[first(), sentence(1, 3)]);
    room.hear(300);
    room.expect(&[]);
    room.hear(200);
    room.expect(&[sentence(2, 3)]);
    room.hear(500);
    room.expect(&[sentence(3, 3)]);
    room.hear(350);
    room.expect(&[]);
    room.hear(100);
    room.expect(&[ended()]);
    assert!(room.is_silent_after(1510));
}

#[test]
fn everything_names_the_event_that_asked() {
    let mut room = open_quiet_room(&Tone::new(200));
    room.mouth.speak(41, SPEECH, "One.", false, 1);
    let told = room.hear_until_told(3);
    assert_eq!(told, [(41, first()), (41, sentence(1, 1)), (41, ended())]);
}

#[test]
fn a_long_sentence_is_told_again_only_while_it_goes_on() {
    let voice = Tone::new(9_000);
    let mut room = open_quiet_room(&voice);
    room.speak("One.");
    room.wait_for(&voice, 8_000);
    room.hear(100);
    room.expect(&[first(), sentence(1, 1)]);

    // What was heard while the first ones were told can still count once.
    thread::sleep(Duration::from_millis(1100));
    room.told.try_iter().for_each(drop);
    thread::sleep(Duration::from_millis(1100));
    assert_eq!(room.told.try_iter().count(), 0);
    room.hear(100);
    room.expect(&[sentence(1, 1)]);
}

#[test]
fn after_a_stop_nothing_is_heard_or_told() {
    let voice = Tone::new(9_000);
    let mut room = open_quiet_room(&voice);
    room.speak("One. Two.");
    room.wait_for(&voice, 9_500);
    room.hear(300);
    room.expect(&[first(), sentence(1, 2)]);

    room.mouth.stop();
    // The voice need not wait until the speaker takes the rest.
    wait_until(|| voice.list_said() == ["One.", "Two.", "interrupted"]);
    room.hear(2_000);
    room.expect(&[]);
    assert!(room.is_silent_after(340));
}

/// The limiter makes everything a little later. So the voice has ended, and its end is not heard.
fn hear_almost_to_the_end(room: &Room) {
    let tape = room.tape.as_ref().unwrap();
    tape.advance(Duration::from_micros(500_500));
}

#[test]
fn the_end_can_be_heard_much_later() {
    let voice = Tone::new(500);
    let mut room = open_quiet_room(&voice);
    room.speak("One.");
    room.wait_for(&voice, 499);
    hear_almost_to_the_end(&room);
    room.expect(&[first(), sentence(1, 1)]);
    thread::sleep(Duration::from_millis(1_200));
    room.expect(&[]);
    room.hear(2);
    room.expect(&[ended()]);
}

#[test]
fn a_mouth_does_not_mistake_the_end_of_another_for_its_own() {
    let old = Tone::new(500);
    let mut room = open_quiet_room(&old);
    room.speak("One.");
    room.wait_for(&old, 499);
    hear_almost_to_the_end(&room);
    room.expect(&[first(), sentence(1, 1)]);

    let (sender, told) = channel();
    let tell = move |_, event| sender.send(event).unwrap();
    // It has nothing to say yet.
    let slow = Slow(Arc::new(Barrier::new(2)));
    let next = Mouth::new(room.sound.clone(), None, Box::new(slow.clone()), tell);
    room.mouth = next;
    room.speak("Two.");
    room.hear(2);
    assert_eq!(told.recv_timeout(LOOK), Err(RecvTimeoutError::Timeout));
    room.mouth.stop();
    slow.0.wait();
    thread::sleep(LOOK);
    room.hear(500);
    assert!(room.is_silent_after(503));
}

#[test]
fn it_goes_on_with_the_interrupted_sentence() {
    let voice = Tone::new(500);
    let mut room = open_quiet_room(&voice);
    room.speak(TEXT);
    room.wait_for(&voice, 1500);
    room.hear(700);
    room.expect(&[first(), sentence(1, 3), sentence(2, 3)]);
    room.mouth.stop();

    // The same speech, although the mixer has seen it already.
    room.mouth.speak(2, SPEECH, TEXT, false, 2);
    let told = events(room.hear_until_told(4));
    assert_eq!(told, [first(), sentence(2, 3), sentence(3, 3), ended()]);
}

#[test]
fn a_new_speech_replaces_the_old_one() {
    let voice = Tone::new(9_000);
    let mut room = open_quiet_room(&voice);
    room.speak("Old.");
    room.wait_for(&voice, 8_000);
    room.hear(100);
    room.expect(&[first(), sentence(1, 1)]);

    room.mouth.speak(2, SpeechId(8), "New.", false, 1);
    let told = room.hear_until_told(2);
    assert!(told.iter().all(|(asked_by, _)| *asked_by == 2), "{told:?}");
    let speech = SpeechId(8);
    assert_eq!(told[0].1, Event::VoiceFirst { speech });
}

#[test]
fn a_failure_is_told_when_all_before_it_was_heard() {
    let voice = Tone::failing_at("Three.");
    let mut room = open_quiet_room(&voice);
    room.speak(TEXT);
    room.wait_for(&voice, 1000);
    room.hear(900);
    room.expect(&[first(), sentence(1, 3), sentence(2, 3)]);
    // The next voice begins with the sentence that was told last, so that is the missing one.
    let told = events(room.hear_until_told(2));
    assert_eq!(told, [sentence(3, 3), failed(Problem::Network)]);
    room.hear(1_000);
    room.expect(&[]);
}

#[test]
fn a_failure_of_the_first_sentence_is_told_at_once() {
    let mut room = open_quiet_room(&Tone::failing_at("One."));
    room.speak(TEXT);
    room.expect(&[failed(Problem::Network)]);
}

#[test]
fn whatever_cannot_be_heard_has_failed() {
    let mut room = open_quiet_room(&Tone::new(0));
    room.speak(TEXT);
    room.expect(&[failed(Problem::Voice)]);
    room.speak("🙂");
    room.expect(&[failed(Problem::Voice)]);
    room.mouth.speak(1, SPEECH, TEXT, false, 4);
    room.expect(&[failed(Problem::Voice)]);
}

#[test]
fn a_lost_speaker_is_a_failure() {
    let mut room = open_quiet_room(&Tone::new(500));
    room.tape = None;
    room.speak(TEXT);
    room.expect(&[failed(Problem::Voice)]);
}

#[test]
fn a_speaker_that_is_lost_meanwhile_is_a_failure_in_that_sentence() {
    let voice = Tone::new(1_000);
    let mut room = open_quiet_room(&voice);
    room.speak("One.");
    room.wait_for(&voice, 1_000);
    room.hear(100);
    room.expect(&[first(), sentence(1, 1)]);
    room.tape = None;
    room.expect(&[failed(Problem::Voice)]);

    // The voice is far ahead, but its last sentence is not the missing one.
    let voice = Tone::new(1_000);
    let mut room = open_quiet_room(&voice);
    room.speak(&"Yes. ".repeat(12));
    room.wait_for(&voice, 9_500);
    room.hear(1_100);
    room.expect(&[first(), sentence(1, 12), sentence(2, 12)]);
    room.tape = None;
    room.expect(&[failed(Problem::Voice)]);
}

#[test]
fn a_speech_that_somebody_else_silences_has_failed() {
    let voice = Tone::new(1_000);
    let mut room = open_quiet_room(&voice);
    room.speak(TEXT);
    room.wait_for(&voice, 3_000);
    room.hear(100);
    room.expect(&[first(), sentence(1, 3)]);
    room.sound.cue(Cue::Listening, 0, 0);
    room.hear(1_000);
    room.expect(&[failed(Problem::Voice)]);
}

#[test]
fn a_sentence_without_a_sound_is_missing() {
    let voice = Tone {
        is_silent_at: Some("Two."),
        ..Tone::new(500)
    };
    let mut room = open_quiet_room(&voice);
    room.speak(TEXT);
    let told = events(room.hear_until_told(4));
    let missing = [sentence(2, 3), failed(Problem::Voice)];
    assert_eq!(told, [[first(), sentence(1, 3)], missing].concat());
}

#[test]
fn the_local_voice_takes_over() {
    let (usual, local) = (Tone::failing_at("Two."), Tone::new(500));
    let mut room = open_room(&usual, &local);
    room.speak(TEXT);
    let told = events(room.hear_until_told(4));
    assert_eq!(told[2..], [sentence(2, 3), failed(Problem::Network)]);

    room.mouth.speak(2, SPEECH, TEXT, true, 2);
    let told = events(room.hear_until_told(4));
    assert_eq!(told, [first(), sentence(2, 3), sentence(3, 3), ended()]);
    assert_eq!(usual.list_said(), ["One."]);
    assert_eq!(local.list_said(), ["Two.", "Three."]);
}

#[test]
fn no_voice_begins_a_speech_that_was_silenced_while_it_waited() {
    let replace = |mouth: &mut Mouth, _: &mut Room| {
        mouth.speak(1, SpeechId(3), "Three.", false, 1);
    };
    assert_eq!(silence_while_it_waits(replace, &["Three."]), ["Three."]);
    let nothing = [""; 0];
    let stop = |mouth: &mut Mouth, _: &mut Room| mouth.stop();
    assert_eq!(silence_while_it_waits(stop, &[]), nothing);
    // The mouth knows nothing of these, and what it follows takes a while to tell.
    let stop_all = |_: &mut Mouth, room: &mut Room| {
        room.sound.stop(99);
        room.hear(100);
    };
    assert_eq!(silence_while_it_waits(stop_all, &[]), nothing);
    let lose = |_: &mut Mouth, room: &mut Room| room.tape = None;
    assert_eq!(silence_while_it_waits(lose, &[]), nothing);
}

/// What the voice was asked for behind "One.", while nothing is heard. "Two." is silenced before the
/// voice is free.
fn silence_while_it_waits(
    silence: impl FnOnce(&mut Mouth, &mut Room),
    awaited: &[&str],
) -> Vec<String> {
    let mut room = open_quiet_room(&Tone::new(500));
    let (gate, tone) = (Arc::new(Barrier::new(2)), Tone::new(100));
    let held = Held {
        gate: Some(gate.clone()),
        tone: tone.clone(),
    };
    let usual = Some(Box::new(held) as Box<dyn Voice>);
    let mut mouth = Mouth::new(
        room.sound.clone(),
        usual,
        Box::new(Tone::new(100)),
        |_, _| {},
    );
    for (number, text) in [(1, "One."), (2, "Two.")] {
        mouth.speak(1, SpeechId(number), text, false, 1);
        thread::sleep(LOOK);
    }
    silence(&mut mouth, &mut room);
    gate.wait();
    let list_later = || {
        let said = tone.list_said().into_iter();
        said.filter(|it| it != "One." && it != "interrupted")
    };
    wait_until(|| list_later().count() >= awaited.len());
    thread::sleep(LOOK);
    list_later().collect()
}
