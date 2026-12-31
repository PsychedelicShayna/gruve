//! What the assistant says aloud, with a voice that gives a tone for every sentence. These tests run
//! in real time, because the voice has threads of its own.

mod common;

use std::f32::consts::TAU;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use common::neopi::{Act, Reply, Shared, launcher};
use common::room::Room;
use common::{World, begin_with_voice, find_cues};
use gruve_aloud::{LocalVoice, Voice};
use gruve_events::{Command, EarState, Envelope, Event, Problem, Tool};
use gruve_sound::Tape;
use tokio::time::{sleep, timeout};

const RATE: u32 = 24_000;
const TEXT: &str = "It opens at noon. It closes at six. It is free.";
const SENTENCE: Duration = Duration::from_millis(1_200);

/// Every sentence that it was asked for.
type Said = Arc<Mutex<Vec<String>>>;

#[derive(Default)]
struct Tone {
    said: Said,
    /// It breaks in the second sentence.
    is_broken: bool,
}

impl Voice for Tone {
    fn rate(&self) -> u32 {
        RATE
    }

    fn say(&mut self, sentence: &str, sink: &mut dyn FnMut(&[f32]) -> bool) -> Result<(), Problem> {
        self.said.lock().unwrap().push(sentence.to_owned());
        if self.is_broken && sentence.contains("closes") {
            return Err(Problem::Voice);
        }
        let samples = 0..(SENTENCE.as_secs_f32() * RATE as f32) as u32;
        let tone = samples.map(|it| 0.3 * (TAU * 200.0 * it as f32 / RATE as f32).sin());
        let tone: Vec<_> = tone.collect();
        let _ = tone.chunks(1_000).all(sink);
        Ok(())
    }
}

/// It never gets to the first word.
#[derive(Clone, Default)]
struct Slow {
    is_thinking: Arc<AtomicBool>,
    /// Nobody has it any more.
    is_gone: Arc<AtomicBool>,
}

struct Lent(Slow);

impl Drop for Lent {
    fn drop(&mut self) {
        self.0.is_gone.store(true, Ordering::Relaxed);
    }
}

impl Voice for Lent {
    fn rate(&self) -> u32 {
        RATE
    }

    fn say(&mut self, _: &str, sink: &mut dyn FnMut(&[f32]) -> bool) -> Result<(), Problem> {
        self.0.is_thinking.store(true, Ordering::Relaxed);
        while sink(&[]) {
            thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }
}

struct Scene {
    world: World,
    room: Room,
    script: Shared,
    said: Said,
    tape: Tape,
}

async fn begin(replies: Vec<Reply>, is_broken: bool) -> Scene {
    let said = Said::default();
    let voice = Tone {
        said: Arc::clone(&said),
        is_broken,
    };
    let scene = begin_with(replies, Box::new(voice)).await;
    Scene { said, ..scene }
}

async fn begin_with(replies: Vec<Reply>, voice: Box<dyn Voice>) -> Scene {
    let script = Shared::default();
    script.lock().unwrap().replies = replies.into();
    let (room, tape) = (Room::default(), Tape::default());
    let neopi = launcher(script.clone());
    let mut world = begin_with_voice(neopi, room.launcher(), voice, tape.clone()).await;
    let is_asleep = |event: &Event| {
        matches!(
            event,
            Event::Ear {
                state: EarState::Asleep,
                ..
            }
        )
    };
    world.wait_for(is_asleep).await;
    Scene {
        world,
        room,
        script,
        said: Said::default(),
        tape,
    }
}

fn answer_aloud() -> Vec<Reply> {
    let acts = vec![Act::Report("received", "I look."), Act::Speak(TEXT)];
    vec![Reply::Turn(acts)]
}

#[tokio::test]
async fn a_named_steer_stops_the_voice_and_reaches_the_same_session_before_media_resumes() {
    let script = Shared::default();
    script.lock().unwrap().replies = [
        Reply::Turn(vec![
            Act::Report("received", "Listening."),
            Act::Speak("Sentence one. Sentence two. Sentence three. Sentence four. Sentence five. Sentence six."),
        ]),
        Reply::Turn(vec![Act::Report("complete", "Changed.")]),
    ].into();
    let folder = tempfile::tempdir().unwrap();
    let speaker = gruve_converse::Speaker::on_tape(gruve_sound::Pack::built_in(), Tape::default())
        .with_voice(Box::new(Tone::default()));
    let room = Room::default();
    let music = common::music::Music::new(false);
    let (mut conversation, handle) = common::prepare_speaking(
        &folder,
        launcher(script.clone()),
        room.launcher(),
        None,
        music.helpers(),
        speaker,
    );
    conversation.set_wake_words(true);
    let mut world = common::run(folder, conversation, handle).await;
    sleep(Duration::from_millis(1400)).await;
    world.type_in("Tell me the first answer.").await;
    timeout(
        Duration::from_secs(14),
        world.wait_for(|e| matches!(e, Event::VoiceFirst { .. })),
    )
    .await
    .unwrap();
    room.say("Computer, steer, use the other file.").await;
    let result = timeout(
        Duration::from_secs(8),
        world.wait_for(|e| matches!(e, Event::PromptAccepted { .. })),
    )
    .await;
    assert!(
        result.is_ok(),
        "no replacement reached NeoPi: {:?}",
        world.handle.ask_status().await.unwrap().listening
    );
    let events = result.unwrap();
    assert!(events.iter().any(|e| matches!(
        e.event,
        Event::User {
            command: Command::YieldVoice
        }
    )));
    assert!(!events.iter().any(|e| matches!(
        e.event,
        Event::User {
            command: Command::Stop
        }
    )));
    let prompts = script.lock().unwrap().prompts.clone();
    assert_eq!(prompts.len(), 2);
    assert!(prompts[1].ends_with("As heard: use the other file.\n"));
    assert_eq!(script.lock().unwrap().programs, 1);
    world.handle.end().await;
    world.running.take().unwrap().await.unwrap();
}

/// Each sentence once, however often it was told.
fn list_sentences(events: &[Envelope]) -> Vec<(u16, u16)> {
    let told = events.iter().filter_map(|envelope| match envelope.event {
        Event::VoiceSentence { index, of, .. } => Some((index, of)),
        _ => None,
    });
    let mut told: Vec<_> = told.collect();
    told.dedup();
    told
}

fn is_ended(event: &Event) -> bool {
    matches!(event, Event::VoiceEnded { .. })
}

fn is_second_sentence(event: &Event) -> bool {
    matches!(event, Event::VoiceSentence { index: 2, .. })
}

fn is_about_the_voice(event: &Event) -> bool {
    matches!(
        event,
        Event::VoiceFirst { .. }
            | Event::VoiceSentence { .. }
            | Event::VoiceEnded { .. }
            | Event::VoiceFailed { .. }
    )
}

#[tokio::test]
async fn an_answer_is_read_aloud() {
    let mut scene = begin(answer_aloud(), false).await;
    let asked = scene.world.type_in("When is the library open?").await;
    let events = scene.world.wait_for(is_ended).await;

    assert_eq!(list_sentences(&events), [(1, 3), (2, 3), (3, 3)]);
    assert_eq!(scene.said.lock().unwrap().len(), 3);
    // The voice has a cause like everything else.
    let mut about_it = events.iter().filter(|it| is_about_the_voice(&it.event));
    assert!(about_it.all(|it| it.cause.is_some_and(|cause| cause > asked)));
    let loud = scene
        .tape
        .samples()
        .iter()
        .filter(|it| it.abs() > 0.1)
        .count();
    assert!(loud > 0);

    let status = scene.world.handle.ask_status().await.unwrap();
    assert_eq!(status.snapshot.speaking, None);
    assert!(!status.is_waiting);
}

/// Like the others, but with the voice that people hear.
#[tokio::test]
#[ignore = "needs the program and the model of the real voice"]
async fn the_real_voice_reads_an_answer() {
    let find = |name| std::env::var_os(name).expect(name).into();
    let voice = LocalVoice::new(find("GRUVE_VOICE_PROGRAM"), find("GRUVE_VOICE_MODEL"));
    let mut scene = begin_with(answer_aloud(), Box::new(voice)).await;
    scene.world.type_in("When is the library open?").await;
    let events = scene.world.wait_for(is_ended).await;

    assert_eq!(list_sentences(&events), [(1, 3), (2, 3), (3, 3)]);
    let find = |wanted: fn(&Event) -> bool| events.iter().find(|it| wanted(&it.event)).unwrap();
    let asked = find(|event| {
        matches!(
            event,
            Event::ToolCall {
                tool: Tool::Speak { .. },
                ..
            }
        )
    });
    let first = find(|event| matches!(event, Event::VoiceFirst { .. }));
    let ended = find(is_ended);
    let waited = first.mono_ms - asked.mono_ms;
    let lasted = ended.mono_ms - first.mono_ms;
    eprintln!("the first word after {waited} ms, all of it in {lasted} ms");
    assert!((2_000..15_000).contains(&lasted));
}

#[tokio::test]
async fn the_voice_makes_room_for_a_person_and_then_goes_on() {
    let mut scene = begin(answer_aloud(), false).await;
    scene.world.type_in("When is the library open?").await;
    scene.world.wait_for(is_second_sentence).await;

    // The first press opens the microphone, which hears the end of the voice. The second one closes
    // it without a word.
    scene.world.tell(Event::KeyTalk { down: true }).await;
    sleep(Duration::from_millis(20)).await;
    let echo = Duration::from_millis(150);
    scene.room.sound(Some("It closes."), echo).await;
    sleep(SENTENCE).await;
    assert!(scene.room.is_open());
    let status = scene.world.handle.ask_status().await.unwrap();
    assert_eq!(status.snapshot.speaking.unwrap().sentence, 2);
    let pressed = scene.world.tell(Event::KeyTalk { down: true }).await;

    let is_pressed = |event: &Event| matches!(event, Event::KeyTalk { .. });
    let mut events = scene.world.wait_for(is_pressed).await;
    events.extend(scene.world.wait_for(is_pressed).await);
    assert_eq!(events.last().unwrap().seq, pressed);
    let opened = events.iter().position(|it| is_pressed(&it.event)).unwrap();
    let mut meanwhile = events[opened..].iter();
    let is_wrong =
        |event: &Event| is_about_the_voice(event) || matches!(event, Event::SpeechStart { .. });
    assert!(!meanwhile.any(|it| is_wrong(&it.event)));

    let events = scene.world.wait_for(is_ended).await;
    assert_eq!(list_sentences(&events), [(2, 3), (3, 3)]);
    let firsts = events
        .iter()
        .filter(|it| matches!(it.event, Event::VoiceFirst { .. }));
    assert_eq!(firsts.count(), 1);
    assert_eq!(scene.script.lock().unwrap().prompts.len(), 1);
}

#[tokio::test]
async fn stop_ends_the_voice() {
    let mut scene = begin(answer_aloud(), false).await;
    scene.world.type_in("When is the library open?").await;
    scene.world.wait_for(is_second_sentence).await;

    let command = Command::Stop;
    let stopped = scene.world.tell(Event::User { command }).await;
    let mut events = Vec::new();
    while let Ok(envelope) = timeout(SENTENCE * 3, scene.world.next()).await {
        events.push(envelope);
    }
    events.retain(|envelope| envelope.seq > stopped);
    assert_eq!(find_cues(&events), ["say.cancelled"]);
    assert!(!events.iter().any(|it| is_about_the_voice(&it.event)));
    assert!(!scene.world.handle.ask_status().await.unwrap().is_waiting);
}

/// Its program ends when nobody has it any more.
#[tokio::test]
async fn the_voice_ends_with_the_service() {
    let slow = Slow::default();
    let scene = begin_with(answer_aloud(), Box::new(Lent(slow.clone()))).await;
    scene.world.type_in("When is the library open?").await;
    while !slow.is_thinking.load(Ordering::Relaxed) {
        sleep(Duration::from_millis(5)).await;
    }

    assert!(!slow.is_gone.load(Ordering::Relaxed));
    scene.world.handle.end().await;
    assert!(slow.is_gone.load(Ordering::Relaxed));
}

#[tokio::test]
async fn words_that_nobody_can_read_aloud_are_shown() {
    let told_so = Reply::Turn(vec![Act::Report("complete", "They can read it.")]);
    let mut replies = answer_aloud();
    replies.push(told_so);
    let mut scene = begin(replies, true).await;
    scene.world.type_in("When is the library open?").await;

    let is_shown =
        |event: &Event| matches!(event, Event::Notice { text, .. } if text.contains(TEXT));
    let events = scene.world.wait_for(is_shown).await;
    // The voice got a second try, with the sentence at which it broke.
    let failed = events
        .iter()
        .filter(|it| matches!(it.event, Event::VoiceFailed { .. }));
    assert_eq!(failed.count(), 2);
    let said = scene.said.lock().unwrap().clone();
    let expected = [
        "It opens at noon.",
        "It closes at six.",
        "It closes at six.",
    ];
    assert_eq!(said, expected);
}
