//! The same sockets and RPC protocol as the real service, with a scripted room and assistant.
mod common;

use common::{
    World, find_cues,
    music::Music,
    neopi::{Act, Reply, Shared, launcher},
    prepare_with,
    room::Room,
    run,
};
use gruve_events::{Began, Command, Compaction, EarState, Event, Phrase, Window};
use gruve_journal::Journal;
use gruve_session::Screen;
use std::time::Duration;
use tokio::time::{sleep, timeout};

async fn setup() -> (World, Room, Music, Shared) {
    let room = Room::default();
    let music = Music::new(false);
    let agent = Shared::default();
    agent.lock().unwrap().replies = [
        Reply::Turn(vec![Act::Report("needs_input", "Which one?")]),
        Reply::Turn(vec![Act::Report("complete", "Done")]),
    ]
    .into();
    let folder = tempfile::tempdir().unwrap();
    let (mut conversation, handle) = prepare_with(
        &folder,
        launcher(agent.clone()),
        room.launcher(),
        None,
        music.helpers(),
    );
    conversation.set_wake_words(true);
    let world = run(folder, conversation, handle).await;
    sleep(Duration::from_secs(2)).await;
    assert!(room.is_open());
    (world, room, music, agent)
}

fn is_input(event: &Event) -> bool {
    matches!(
        event,
        Event::SpeechStart { .. }
            | Event::SpeechLevel { .. }
            | Event::SpeechEnd { .. }
            | Event::TextSegment { .. }
            | Event::Addressed { .. }
            | Event::Typed { .. }
            | Event::UttBegan { .. }
    )
}

#[tokio::test(start_paused = true)]
async fn a_spoken_interrupt_replaces_stalled_work_at_the_rpc_boundary() {
    let (mut world, room, _, agent) = setup().await;
    agent.lock().unwrap().replies = [
        Reply::Turn(vec![Act::Report("received", "Checking."), Act::Stall]),
        Reply::Turn(vec![Act::Report("complete", "Corrected.")]),
    ]
    .into();
    room.say("Computer, research the first topic.").await;
    timeout(
        Duration::from_secs(10),
        world.wait_for(|e| matches!(e, Event::ToolCall { .. })),
    )
    .await
    .unwrap();
    room.say("Number One, interrupt, use the second topic.")
        .await;
    let events = world.settle().await;
    {
        let script = agent.lock().unwrap();
        assert_eq!(script.deliveries, ["steer", "abort_and_prompt"]);
        assert!(script.prompts[1].ends_with("As heard: use the second topic.\n"));
    }
    assert!(
        events
            .iter()
            .any(|e| matches!(e.event, Event::PromptDone { aborted: true, .. }))
    );
    world.handle.end().await;
    world.running.take().unwrap().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_dropped_order_has_feedback_and_local_status_cannot_report_old_work() {
    let (mut world, room, music, agent) = setup().await;
    room.say("Number One, compare the violet notebook with")
        .await;
    timeout(
        Duration::from_secs(2),
        world.wait_for(|e| {
            matches!(
                e,
                Event::Ear {
                    state: EarState::Capturing,
                    until_ms: Some(_)
                }
            )
        }),
    )
    .await
    .unwrap();
    music.play(true);
    room.say("An unrelated sentence during playback.").await;
    music.play(false);
    let events = world.settle().await;
    assert!(agent.lock().unwrap().prompts.is_empty());
    assert!(
        find_cues(&events).contains(&"engine.kept"),
        "{:?}",
        find_cues(&events)
    );
    assert!(events.iter().any(
        |e| matches!(&e.event, Event::Notice { text, hint:Some(h), .. }
        if text.contains("Playback") && h.contains("resume draft"))
    ));
    room.say("Number One, what's the status on the sub-agents I asked you to spawn?")
        .await;
    let events = world.settle().await;
    assert!(events.iter().any(|e| matches!(
        e.event,
        Event::User {
            command: Command::UnsentStatus { resumable: true }
        }
    )));
    assert!(agent.lock().unwrap().prompts.is_empty());
    music.play(false);
    sleep(Duration::from_secs(1)).await;
    room.say("Computer, resume draft.").await;
    let preview = world.settle().await;
    assert!(
        preview
            .iter()
            .any(|e| matches!(&e.event, Event::OrderDraft { text, .. }
            if text.contains("violet notebook")))
    );
    room.say("the green one.").await;
    assert!(agent.lock().unwrap().prompts.is_empty());
    room.say("End sequence.").await;
    world.settle().await;
    {
        let script = agent.lock().unwrap();
        assert_eq!(script.prompts.len(), 1);
        assert!(script.prompts[0].contains("compare the violet notebook with the green one."));
        assert!(!script.prompts[0].contains("unrelated"));
    }
    world.handle.end().await;
    world.running.take().unwrap().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn unrelated_orders_never_inherit_words_from_the_interrupted_draft() {
    let (mut world, room, music, agent) = setup().await;
    room.say("Number One, send the confidential file to").await;
    timeout(
        Duration::from_secs(2),
        world.wait_for(|e| {
            matches!(
                e,
                Event::Ear {
                    state: EarState::Capturing,
                    until_ms: Some(_)
                }
            )
        }),
    )
    .await
    .unwrap();
    music.play(true);
    sleep(Duration::from_secs(3)).await;
    music.play(false);
    sleep(Duration::from_secs(2)).await;
    room.say("Computer, what is happening on the library job?")
        .await;
    world.settle().await;
    {
        let script = agent.lock().unwrap();
        assert_eq!(script.prompts.len(), 1);
        assert!(script.prompts[0].contains("previous wake capture: interrupted locally, NOT SENT"));
        assert!(!script.prompts[0].contains("confidential"));
    }
    world.handle.end().await;
    world.running.take().unwrap().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_spoken_answer_is_held_instead_of_talking_over_someone() {
    let (mut world, room, _, agent) = setup().await;
    agent.lock().unwrap().replies = [Reply::Turn(vec![
        Act::Report("received", "On it."),
        Act::Speak("The library opens at nine."),
    ])]
    .into();
    world.type_in("When does the library open?").await;
    sleep(Duration::from_millis(250)).await;
    room.sound(Some("I am on another call."), Duration::from_secs(5))
        .await;
    let events = timeout(
        Duration::from_secs(8),
        world.wait_for(|e| matches!(e, Event::CuePlayed { cue } if cue.name() == "say.attention")),
    )
    .await
    .unwrap();
    let status = world.handle.ask_status().await.unwrap().snapshot;
    assert!(status.speaking.is_none());
    assert_eq!(status.held.unwrap().note, "The library opens at nine.");
    assert!(!events.iter().any(|e| matches!(
        e.event,
        Event::VoiceFirst { .. } | Event::VoiceFailed { .. } | Event::Addressed { .. }
    )));
    assert!(!format!("{events:?}").contains("another call"));
    assert_eq!(agent.lock().unwrap().prompts.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_question_during_other_speech_gets_one_quiet_cue_and_needs_a_name() {
    let (mut world, room, _, agent) = setup().await;
    world.type_in("Find the library.").await;
    sleep(Duration::from_millis(250)).await;
    room.sound(
        Some("I was just speaking to a friend."),
        Duration::from_secs(5),
    )
    .await;
    let events = timeout(
        Duration::from_secs(8),
        world.wait_for(|e| matches!(e, Event::CuePlayed { cue } if cue.name() == "say.attention")),
    )
    .await
    .unwrap();
    let cues = find_cues(&events);
    assert!(!cues.contains(&"say.needs_input"), "{cues:?}");
    assert!(events.iter().any(|e| matches!(
        e.event,
        Event::Ear {
            state: EarState::Knocking,
            ..
        }
    )));
    assert_eq!(
        world.handle.ask_status().await.unwrap().snapshot.ear,
        EarState::Knocked
    );
    sleep(Duration::from_secs(1)).await;
    room.say("Now tell me more.").await;
    sleep(Duration::from_millis(800)).await;
    assert_eq!(agent.lock().unwrap().prompts.len(), 1);
    room.say("Computer, the public library.").await;
    let events = world.settle().await;
    assert!(!find_cues(&events).contains(&"say.attention"));
    assert_eq!(agent.lock().unwrap().prompts.len(), 2);
    world.handle.end().await;
    world.running.take().unwrap().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn locking_also_stops_a_typed_order_during_a_listener_outage() {
    let folder = tempfile::tempdir().unwrap();
    let agent = Shared::default();
    agent.lock().unwrap().replies = [Reply::Turn(vec![Act::Stall])].into();
    let (mut conversation, handle) = common::prepare(&folder, launcher(agent.clone()));
    conversation.set_wake_words(true);
    let mut world = run(folder, conversation, handle).await;
    world.type_in("Explain this window.").await;
    sleep(Duration::from_secs(1)).await;
    let before = world.handle.ask_status().await.unwrap();
    assert!(before.snapshot.run_open && !before.listener_ready);
    assert_eq!(agent.lock().unwrap().prompts.len(), 1);
    assert!(world.handle.screen_changed(Screen::Locked));
    sleep(Duration::from_secs(1)).await;
    let locked = world.handle.ask_status().await.unwrap();
    assert!(locked.wake_paused && !locked.snapshot.run_open);
    assert!(world.settle().await.iter().any(|e| matches!(
        e.event,
        Event::User {
            command: Command::Stop
        }
    )));
}

#[tokio::test(start_paused = true)]
async fn the_session_must_be_active_and_unlocked_to_use_the_microphone() {
    let (mut world, room, _, agent) = setup().await;
    room.say("Computer.").await;
    sleep(Duration::from_millis(450)).await;
    assert!(world.handle.screen_changed(Screen::Locked));
    sleep(Duration::from_secs(1)).await;
    let status = world.handle.ask_status().await.unwrap();
    assert!(status.wake_paused && !status.listener_ready && !room.is_open());
    assert!(
        world
            .handle
            .tell(Event::KeyTalk { down: true })
            .await
            .is_none()
    );
    assert!(world.handle.screen_changed(Screen::Available));
    sleep(Duration::from_secs(2)).await;
    assert!(room.is_open());
    room.say("Open the window.").await;
    world.settle().await;
    assert!(agent.lock().unwrap().prompts.is_empty());
    room.say("Number One, open a window.").await;
    world.settle().await;
    assert_eq!(agent.lock().unwrap().prompts.len(), 1);
    assert!(world.handle.screen_changed(Screen::Unavailable));
    sleep(Duration::from_secs(1)).await;
    assert!(!room.is_open());
}

#[tokio::test(start_paused = true)]
async fn only_an_address_and_one_reply_reach_the_same_session() {
    let (mut world, room, _, agent) = setup().await;
    assert_eq!(agent.lock().unwrap().programs, 1);
    assert!(agent.lock().unwrap().prompts.is_empty());
    room.say("My computer is in the kitchen.").await;
    assert!(world.settle().await.iter().all(|e| !is_input(&e.event)));
    assert!(agent.lock().unwrap().prompts.is_empty());
    room.say("Computer.").await;
    sleep(Duration::from_millis(400)).await;
    let status = world.handle.ask_status().await.unwrap();
    assert_eq!(status.snapshot.ear, EarState::Capturing);
    assert!(agent.lock().unwrap().prompts.is_empty());
    room.say("Where is the library?").await;
    let events = timeout(
        Duration::from_secs(12),
        world.wait_for(|e| {
            matches!(
                e,
                Event::Ear {
                    state: EarState::OpenLong,
                    ..
                }
            )
        }),
    )
    .await
    .unwrap();
    assert!(events.iter().any(|e| matches!(
        e.event,
        Event::UttBegan {
            began: Began::Wake(Phrase::Computer),
            ..
        }
    )));
    sleep(Duration::from_secs(1)).await;
    room.say("The public one.").await;
    let events = world.settle().await;
    assert!(events.iter().any(|e| matches!(
        e.event,
        Event::UttBegan {
            began: Began::Window(Window::Long),
            ..
        }
    )));
    {
        let agent = agent.lock().unwrap();
        assert_eq!(agent.programs, 1);
        assert_eq!(agent.prompts.len(), 2);
        assert!(agent.prompts[0].contains("Where is the library?"));
        assert!(agent.prompts[1].contains("The public one."));
    }
    world.handle.end().await;
    world.running.take().unwrap().await.unwrap();
    let journal = Journal::open(
        &world.folder.path().join("state"),
        &world.folder.path().join("run"),
    )
    .unwrap();
    let history = journal.history().unwrap();
    assert_eq!(
        history
            .iter()
            .filter(|e| matches!(e.event, Event::Addressed { .. }))
            .count(),
        2
    );
    assert!(!format!("{history:?}").contains("kitchen"));
}

#[tokio::test(start_paused = true)]
async fn removed_draft_words_are_live_only_and_do_not_reach_the_assistant() {
    let (mut world, room, _, agent) = setup().await;
    for (speech, visible) in [
        (
            "Computer, listen first. Focus the editor.",
            "Focus the editor.",
        ),
        ("Find tangerines.", "Focus the editor. Find tangerines."),
        ("Scratch that.", "Focus the editor."),
    ] {
        room.say(speech).await;
        let events = world.settle().await;
        assert!(
            events
                .iter()
                .any(|e| matches!(&e.event, Event::OrderDraft { text, .. } if text == visible)),
            "{events:?}"
        );
        assert!(agent.lock().unwrap().prompts.is_empty());
    }
    let mut replay = world.handle.subscribe(Some(0)).await.unwrap();
    while let Ok(Some(line)) = timeout(Duration::from_millis(100), replay.next()).await {
        assert!(!format!("{line:?}").contains("tangerines"));
    }
    room.say("That's all.").await;
    world.settle().await;
    {
        let agent = agent.lock().unwrap();
        assert_eq!(agent.prompts.len(), 1);
        assert!(agent.prompts[0].contains("Focus the editor."));
        assert!(!agent.prompts[0].contains("tangerines"));
    }
    world.handle.end().await;
    world.running.take().unwrap().await.unwrap();
    let journal = Journal::open(
        &world.folder.path().join("state"),
        &world.folder.path().join("run"),
    )
    .unwrap();
    let history = journal.history().unwrap();
    assert!(
        history
            .iter()
            .all(|e| !matches!(&e.event, Event::OrderDraft { .. }))
    );
    assert!(!format!("{history:?}").contains("tangerines"));
}

#[tokio::test(start_paused = true)]
async fn dictation_playback_and_cancellation_never_escape_as_orders() {
    let (mut world, room, music, agent) = setup().await;
    let clip = "Number one, open the library.";
    music.play(true);
    room.say(clip).await;
    music.play(false);
    sleep(Duration::from_secs(1)).await;
    world.tell(Event::Dictation { active: true }).await;
    room.say(clip).await;
    world.tell(Event::Dictation { active: false }).await;
    sleep(Duration::from_secs(1)).await;
    let during = async {
        sleep(Duration::from_millis(2100)).await;
        world
            .tell(Event::User {
                command: Command::Stop,
            })
            .await;
    };
    tokio::join!(room.say(clip), during);
    assert!(world.settle().await.iter().all(|e| !is_input(&e.event)));
    assert!(agent.lock().unwrap().prompts.is_empty());
    room.say(clip).await;
    let events = world.settle().await;
    assert!(events.iter().any(|e| matches!(
        e.event,
        Event::Addressed {
            began: Began::Wake(Phrase::NumberOne),
            ..
        }
    )));
    assert_eq!(agent.lock().unwrap().prompts.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn collection_stays_private_until_an_explicit_end() {
    let (mut world, room, _, agent) = setup().await;
    room.say("Computer, listen first. Open the picture.").await;
    sleep(Duration::from_secs(7)).await;
    room.say("Look at the top left.").await;
    sleep(Duration::from_secs(7)).await;
    assert!(agent.lock().unwrap().prompts.is_empty());
    room.say("That's all.").await;
    let events = world.settle().await;
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e.event, Event::Addressed { .. }))
            .count(),
        1
    );
    let agent = agent.lock().unwrap();
    assert_eq!(agent.prompts.len(), 1);
    assert!(agent.prompts[0].contains("Open the picture. Look at the top left."));
    assert!(!agent.prompts[0].contains("listen first"));
}

#[tokio::test(start_paused = true)]
async fn stop_a_slow_summary_then_accept_one_order_in_the_same_session() {
    let (mut world, _room, _music, agent) = setup().await;
    agent.lock().unwrap().holds_compaction = true;
    world.type_in("Compact yourself.").await;
    sleep(Duration::from_secs(1)).await;
    assert_eq!(agent.lock().unwrap().compactions, 1);
    world
        .tell(Event::User {
            command: Command::Stop,
        })
        .await;
    world.type_in("Explain the result.").await;
    sleep(Duration::from_secs(3)).await;
    let events = world.settle().await;
    assert!(
        !events
            .iter()
            .any(|e| matches!(e.event, Event::CompactDone { .. }))
    );
    let script = agent.lock().unwrap();
    assert_eq!(script.programs, 2);
    assert_eq!(script.fresh_conversations, 0);
    assert_eq!(script.prompts.len(), 1);
    assert!(script.prompts[0].contains("Explain the result."));
}

#[tokio::test(start_paused = true)]
async fn a_spoken_compaction_stays_in_the_same_session_and_skips_the_chat() {
    let (mut world, room, _, agent) = setup().await;
    room.say("Number one. Compact yourself.").await;
    let events = world.settle().await;
    assert!(events.iter().any(|e| matches!(
        e.event,
        Event::CompactDone {
            result: Compaction::Summarised
        }
    )));
    assert!(
        events
            .iter()
            .any(|e| matches!(&e.event, Event::Notice { text, .. } if text.contains("summarised")))
    );
    {
        let session = agent.lock().unwrap();
        assert_eq!(session.compactions, 1);
        assert_eq!(session.fresh_conversations, 0);
        assert!(session.prompts.is_empty());
    }
    world.type_in("Please compact yourself.").await;
    world.settle().await;
    assert_eq!(agent.lock().unwrap().compactions, 2);
    world.type_in("Do not compact yourself.").await;
    world.settle().await;
    let session = agent.lock().unwrap();
    assert_eq!(session.programs, 1);
    assert_eq!(session.compactions, 2);
    assert_eq!(session.prompts.len(), 1);
}
