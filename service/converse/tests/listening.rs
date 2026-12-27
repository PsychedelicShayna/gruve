//! In-memory listener protocol and recorded samples. No sound device.

mod common;

use std::time::Duration;

use common::room::Room;
use common::{World, run, without_a_program};
use gruve_converse::{Conversation, Helpers, Listening, Speaker};
use gruve_events::{Began, EarState, Ending, Event, Phrase};
use gruve_journal::Journal;
use gruve_sound::{Pack, Tape};
use tokio::time::{sleep, timeout};

async fn begin(listening: Listening) -> World {
    let folder = tempfile::tempdir().unwrap();
    let journal = Journal::open(&folder.path().join("state"), &folder.path().join("run")).unwrap();
    let (conversation, handle) = Conversation::new(
        journal,
        without_a_program(),
        listening,
        None,
        Helpers::default(),
        Speaker::on_tape(Pack::built_in(), Tape::default()),
        Vec::new(),
    )
    .unwrap();
    let mut world = run(folder, conversation, handle).await;
    let mut events = world
        .wait_for(|event| {
            matches!(
                event,
                Event::Ear {
                    state: EarState::Asleep,
                    ..
                }
            )
        })
        .await;
    events.extend(world.settle().await);
    assert!(
        !events
            .iter()
            .any(|e| matches!(e.event, Event::UttBegan { .. }))
    );
    world
}

#[tokio::test(start_paused = true)]
async fn each_silence_is_counted_from_the_last_sample_of_speech() {
    for (words, pause) in [("Read the page. Over.", 1600), ("Read the page.", 2900)] {
        let room = Room::default();
        let mut listening = Listening::new(room.launcher());
        listening.limits.end_phrase = Duration::from_millis(1600);
        listening.limits.no_words = Duration::from_millis(2900);
        let mut world = begin(listening).await;
        assert!(!room.is_open());
        world.tell(Event::KeyTalk { down: true }).await;
        sleep(Duration::from_secs(1)).await;
        room.say(words).await;
        let events = timeout(
            Duration::from_secs(6),
            world.wait_for(|e| matches!(e, Event::UttEnded { .. })),
        )
        .await
        .unwrap();
        let to = events
            .iter()
            .find_map(|e| match e.event {
                Event::SpeechEnd { to, .. } => Some(to),
                _ => None,
            })
            .unwrap();
        let ended = events.last().unwrap();
        let elapsed = (ended.audio - to) / 16;
        // VAD needs up to 200 ms to report a new onset; the room sends 100 ms chunks.
        assert!((pause..=pause + 300).contains(&elapsed), "{elapsed} ms");
        assert!(matches!(
            (&ended.event, pause),
            (
                Event::UttEnded {
                    ending: Ending::Phrase(_),
                    ..
                },
                1600
            ) | (
                Event::UttEnded {
                    ending: Ending::NoWords,
                    ..
                },
                2900
            )
        ));
    }
}

#[tokio::test(start_paused = true)]
#[ignore = "needs GRUVE_WAKE_MODEL and GRUVE_WAKE_CLIP"]
async fn computer_opens_a_turn() {
    check_call(
        Phrase::Computer,
        "Computer.",
        "Number one.",
        "GRUVE_WAKE_CLIP",
    )
    .await;
}

#[tokio::test(start_paused = true)]
#[ignore = "needs GRUVE_WAKE_MODEL and GRUVE_NUMBER_ONE_CLIP"]
async fn number_one_opens_a_turn() {
    check_call(
        Phrase::NumberOne,
        "Number one.",
        "Computer.",
        "GRUVE_NUMBER_ONE_CLIP",
    )
    .await;
}

async fn check_call(phrase: Phrase, call: &str, other: &str, clip: &str) {
    let model = std::env::var_os("GRUVE_WAKE_MODEL").unwrap();
    let bytes = std::fs::read(std::env::var_os(clip).unwrap()).unwrap();
    let samples: Vec<_> = bytes
        .as_chunks()
        .0
        .iter()
        .map(|pair| i16::from_le_bytes(*pair))
        .collect();
    let room = Room::default();
    let mut listening = Listening::new(room.launcher());
    listening.enable_wake(phrase, model.as_ref()).unwrap();
    let mut world = begin(listening).await;
    assert!(room.is_open());
    room.say(call).await; // the text alone is not enough
    room.play_clip(samples.clone(), other).await;
    let idle = world.settle().await;
    assert!(
        !idle
            .iter()
            .any(|e| matches!(e.event, Event::UttBegan { .. } | Event::TextSegment { .. }))
    );
    room.play_clip(samples, call).await;
    timeout(
        Duration::from_secs(2),
        world.wait_for(|e| {
            matches!(
                e,
                Event::UttBegan {
                    began: Began::Wake(heard),
                    ..
                } if *heard == phrase
            )
        }),
    )
    .await
    .unwrap();
    sleep(Duration::from_secs(1)).await;
    room.say("Read the page.").await;
    let events = timeout(
        Duration::from_secs(2),
        world.wait_for(|e| matches!(e, Event::TextSegment { .. })),
    )
    .await
    .unwrap();
    assert!(
        matches!(&events.last().unwrap().event, Event::TextSegment { text, .. } if text == "Read the page.")
    );
}
