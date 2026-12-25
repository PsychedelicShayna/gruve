//! A spoken order against the real `gruve-listen`, which plays a file in place of the microphone.
//! NeoPi follows a script. It needs the program in `PATH` and its models:
//!
//! ```sh
//! GRUVE_LISTENER_MODELS=… cargo test --test real_listener -- --ignored
//! ```

mod common;

use std::path::Path;
use std::time::Duration;

use common::neopi::{Act, Reply, Shared, launcher};
use common::{begin_listening, find_cues};
use gruve_converse::launch_listener;
use gruve_events::{Cue, EarState, Event, KeptWhy, Rest, UttId};
use tokio::time::timeout;

const RECORDING: &str = "../../hear/listener/fixtures/known/jfk.wav";
const LIMIT: Duration = Duration::from_secs(60);

/// The recording and then silence, because the end of the file would be the end of the microphone.
fn write_recording(path: &Path) {
    let mut file = std::fs::read(RECORDING).unwrap();
    file.extend(vec![0; 2 * 16_000 * 20]);
    let samples_begin = file.windows(4).position(|four| four == b"data").unwrap() + 8;
    for begin in [8, samples_begin] {
        let size = (file.len() - begin) as u32;
        file[begin - 4..begin].copy_from_slice(&size.to_le_bytes());
    }
    std::fs::write(path, file).unwrap();
}

#[tokio::test]
#[ignore = "needs the real listener and its models"]
async fn a_recorded_voice_reaches_the_assistant() {
    let folder = tempfile::tempdir().unwrap();
    let recording = folder.path().join("voice.wav");
    write_recording(&recording);
    let script = Shared::default();
    script.lock().unwrap().replies = [Reply::Turn(vec![Act::Report("yes", "Noted.")])].into();
    let source = format!("file:{}", recording.display());
    let socket = folder.path().join("listener.sock");
    let listener = launch_listener(socket, vec!["--source".to_owned(), source]);
    let mut world = begin_listening(launcher(script.clone()), listener).await;

    let is_asleep = |event: &Event| {
        let state = EarState::Asleep;
        matches!(event, Event::Ear { state: it, .. } if *it == state)
    };
    timeout(LIMIT, world.wait_for(is_asleep)).await.unwrap();
    world.tell(Event::KeyTalk { down: true }).await;
    let is_rest = |event: &Event| matches!(event, Event::UttRest { .. });
    let events = timeout(LIMIT, world.wait_for(is_rest)).await.unwrap();
    for envelope in &events {
        if !matches!(envelope.event, Event::SpeechLevel { .. }) {
            println!("{envelope:?}");
        }
    }

    let is_done = |event: &Event| {
        matches!(
            event,
            Event::UttRest {
                rest: Rest::Done,
                ..
            }
        )
    };
    assert!(events.iter().any(|envelope| is_done(&envelope.event)));
    assert!(find_cues(&events).contains(&Cue::Transcribed.name()));
    let prompts = script.lock().unwrap().prompts.clone();
    let words = "ask what you can do for your country";
    assert!(prompts[0].to_lowercase().contains(words), "{}", prompts[0]);
}

/// The recogniser has only what was written to the disk before GRUVE was killed.
#[tokio::test]
#[ignore = "needs the real listener and its models"]
async fn half_a_sentence_survives_a_restart() {
    let folder = tempfile::tempdir().unwrap();
    let recording = folder.path().join("voice.wav");
    write_recording(&recording);
    let script = Shared::default();
    script.lock().unwrap().replies = [Reply::Turn(vec![Act::Report("yes", "Noted.")])].into();
    let launch = |name: &str| {
        let source = format!("file:{}", recording.display());
        launch_listener(
            folder.path().join(name),
            vec!["--source".to_owned(), source],
        )
    };
    let mut world = begin_listening(launcher(script.clone()), launch("first.sock")).await;

    let is_asleep = |event: &Event| {
        let state = EarState::Asleep;
        matches!(event, Event::Ear { state: it, .. } if *it == state)
    };
    timeout(LIMIT, world.wait_for(is_asleep)).await.unwrap();
    world.tell(Event::KeyTalk { down: true }).await;
    let has_words = |event: &Event| matches!(event, Event::UttText { .. });
    timeout(LIMIT, world.wait_for(has_words)).await.unwrap();
    let is_speaking = |event: &Event| matches!(event, Event::SpeechStart { .. });
    timeout(LIMIT, world.wait_for(is_speaking)).await.unwrap();

    let (mut world, snapshot) = world
        .crash(launcher(script.clone()), launch("second.sock"))
        .await;
    let kept: Vec<_> = snapshot.kept.iter().map(|it| (it.utt, it.why)).collect();
    assert_eq!(kept, [(UttId(1), KeptWhy::Restarted)]);
    assert!(script.lock().unwrap().prompts.is_empty());

    let (utt, send) = (UttId(1), true);
    world.tell(Event::KeptChosen { utt, send }).await;
    let is_rest = |event: &Event| matches!(event, Event::UttRest { .. });
    let events = timeout(LIMIT, world.wait_for(is_rest)).await.unwrap();
    let last = &events.last().unwrap().event;
    let rest = Rest::Done;
    assert_eq!(*last, Event::UttRest { utt, rest });
    let prompts = script.lock().unwrap().prompts.clone();
    assert!(prompts[0].contains("fellow Americans"), "{}", prompts[0]);
    println!("{}", prompts[0]);
}
