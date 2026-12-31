//! A spoken order against the real `gruve-listen`, which plays a file in place of the microphone.
//! NeoPi follows a script. It needs the program in `PATH` and its models:
//!
//! ```sh
//! GRUVE_LISTENER_MODELS=… cargo test --test real_listener -- --ignored
//! ```

mod common;

use std::path::Path;
use std::time::Duration;

use common::music::Music;
use common::neopi::{Act, Reply, Shared, launcher};
use common::{begin_listening, begin_with_help, find_cues};
use gruve_converse::{Helpers, launch_listener};
use gruve_events::{Cue, EarState, Event, KeptWhy, Rest, UttId};
use tokio::time::timeout;

const RECORDING: &str = "../../hear/listener/fixtures/known/jfk.wav";
const LIMIT: Duration = Duration::from_secs(60);
/// "And so, my fellow Americans", and nothing of "ask not", as a number of samples.
const FIRST_WORDS: usize = 44_000;

/// Exercise the hands-free route with a WAV, without ever opening a microphone.
/// Leave enough initial silence to load the local decoder before a single addressed instruction
/// with a payload, e.g. "Computer, steer, use the blue notebook".
#[tokio::test]
#[ignore = "needs local listener models and GRUVE_ROUTE_WAV, GRUVE_ROUTE_MODE, GRUVE_ROUTE_WORD"]
async fn an_addressed_recording_routes_the_spoken_control() {
    let folder = tempfile::tempdir().unwrap();
    let path = std::env::var("GRUVE_ROUTE_WAV").expect("a local WAV file");
    assert!(Path::new(&path).is_file());
    let mode = std::env::var("GRUVE_ROUTE_MODE").unwrap();
    let keyword = std::env::var("GRUVE_ROUTE_WORD").unwrap();
    let script = Shared::default();
    script.lock().unwrap().replies = [Reply::Turn(vec![Act::Report("complete", "Noted.")])].into();
    let listener = launch_listener(
        folder.path().join("listener.sock"),
        vec!["--source".to_owned(), format!("file:{path}")],
    );
    let (mut conversation, handle) = common::prepare_with(
        &folder,
        launcher(script.clone()),
        listener,
        None,
        Music::new(false).helpers(),
    );
    conversation.set_wake_words(true);
    let mut world = common::run(folder, conversation, handle).await;
    let began = tokio::time::Instant::now();
    timeout(LIMIT, async {
        loop {
            if world.handle.ask_status().await.unwrap().listener_ready {
                eprintln!("Listener ready after {:?}", began.elapsed());
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("local decoder never became ready");
    let events = timeout(
        LIMIT,
        world.wait_for(|e| matches!(e, Event::PromptAccepted { .. } | Event::MicDown { .. })),
    )
    .await
    .unwrap();
    assert!(
        matches!(events.last().unwrap().event, Event::PromptAccepted { .. }),
        "recording ended before dispatch, cues: {:?}",
        find_cues(&events)
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e.event, Event::Addressed { .. }))
    );
    {
        let agent = script.lock().unwrap();
        assert_eq!(agent.deliveries, [mode]);
        assert_eq!(agent.prompts.len(), 1);
        assert!(
            agent.prompts[0]
                .to_lowercase()
                .contains(&keyword.to_lowercase())
        );
    }
    world.handle.end().await;
    world.running.take().unwrap().await.unwrap();
}

/// So many samples of the recording and then silence, because the end of the file would be the end of
/// the microphone.
fn write_recording(path: &Path, length: usize) {
    let mut file = std::fs::read(RECORDING).unwrap();
    let samples_begin = file.windows(4).position(|four| four == b"data").unwrap() + 8;
    file.truncate(samples_begin.saturating_add(length.saturating_mul(2)));
    file.extend(vec![0; 2 * 16_000 * 20]);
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
    write_recording(&recording, usize::MAX);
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

/// GRUVE is killed when this happens after the first words of so much of the recording. Then the person
/// wants what was kept to be sent. Returns what became of it, and what the assistant got.
async fn send_after_crash(
    length: usize,
    is_time: fn(&Event) -> bool,
    help: impl Fn() -> Helpers,
) -> (Vec<Event>, Vec<String>) {
    let folder = tempfile::tempdir().unwrap();
    let recording = folder.path().join("voice.wav");
    write_recording(&recording, length);
    let script = Shared::default();
    script.lock().unwrap().replies = [Reply::Turn(vec![Act::Report("yes", "Noted.")])].into();
    let launch = |name: &str| {
        let source = format!("file:{}", recording.display());
        launch_listener(
            folder.path().join(name),
            vec!["--source".to_owned(), source],
        )
    };
    let first = launch("first.sock");
    let mut world = begin_with_help(launcher(script.clone()), first, help()).await;

    let is_asleep = |event: &Event| {
        let state = EarState::Asleep;
        matches!(event, Event::Ear { state: it, .. } if *it == state)
    };
    timeout(LIMIT, world.wait_for(is_asleep)).await.unwrap();
    world.tell(Event::KeyTalk { down: true }).await;
    let has_words = |event: &Event| matches!(event, Event::UttText { .. });
    timeout(LIMIT, world.wait_for(has_words)).await.unwrap();
    timeout(LIMIT, world.wait_for(is_time)).await.unwrap();

    let (mut world, snapshot) = world
        .crash_with_help(launcher(script.clone()), launch("second.sock"), help())
        .await;
    let kept: Vec<_> = snapshot.kept.iter().map(|it| (it.utt, it.why)).collect();
    assert_eq!(kept, [(UttId(1), KeptWhy::Restarted)]);
    assert!(script.lock().unwrap().prompts.is_empty());

    let (utt, send) = (UttId(1), true);
    world.tell(Event::KeptChosen { utt, send }).await;
    let is_rest = |event: &Event| matches!(event, Event::UttRest { .. });
    let events = timeout(LIMIT, world.wait_for(is_rest)).await.unwrap();
    let events = events.into_iter().map(|envelope| envelope.event).collect();
    let prompts = script.lock().unwrap().prompts.clone();
    (events, prompts)
}

/// The recogniser has only what was written to the disk before GRUVE was killed.
#[tokio::test]
#[ignore = "needs the real listener and its models"]
async fn an_order_survives_a_restart() {
    let (events, prompts) = send_after_crash(FIRST_WORDS, |_| true, Helpers::default).await;

    let (utt, rest) = (UttId(1), Rest::Done);
    assert_eq!(events.last(), Some(&Event::UttRest { utt, rest }));
    assert!(prompts[0].contains("fellow Americans"), "{}", prompts[0]);
}

fn is_speaking(event: &Event) -> bool {
    matches!(event, Event::SpeechStart { .. })
}

/// Nobody could tell GRUVE of the word that it was killed in, but the recording has it. If GRUVE does
/// not know what this PC plays, that word can be from a video, so the order is not sent.
#[tokio::test]
#[ignore = "needs the real listener and its models"]
async fn half_a_sentence_is_kept_after_a_restart() {
    let (events, prompts) = send_after_crash(usize::MAX, is_speaking, Helpers::default).await;

    let is_kept = |event: &Event| {
        let rest = |it: &Rest| matches!(it, Rest::Kept(_));
        matches!(event, Event::UttRest { rest: it, .. } if rest(it))
    };
    assert!(events.last().is_some_and(is_kept), "{events:?}");
    let has_last_word = |event: &Event| match event {
        Event::TextWhole { text, .. } => text.to_lowercase().contains("americans, ask"),
        _ => false,
    };
    assert!(events.iter().any(has_last_word), "{events:?}");
    assert!(prompts.is_empty(), "{prompts:?}");
}

#[tokio::test]
#[ignore = "needs the real listener and its models"]
async fn half_a_sentence_from_a_silent_pc_goes_out_with_its_last_word() {
    let silence = || Music::new(false).helpers();
    let (events, prompts) = send_after_crash(usize::MAX, is_speaking, silence).await;

    let (utt, rest) = (UttId(1), Rest::Done);
    assert_eq!(events.last(), Some(&Event::UttRest { utt, rest }));
    let prompt = prompts[0].to_lowercase();
    assert!(prompt.contains("americans, ask"), "{prompt}");
}
