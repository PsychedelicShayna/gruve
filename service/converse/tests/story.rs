//! What a person reads who types an order.

mod common;

use common::neopi::{Act, Reply, Shared, launcher};
use common::{World, begin_with, read_snapshot};
use gruve_converse::Story;
use gruve_events::{Command, Event, Line};

async fn begin_with_replies(replies: Vec<Reply>) -> World {
    let script = Shared::default();
    script.lock().unwrap().replies = replies.into();
    begin_with(launcher(script)).await
}

async fn read_story(replies: Vec<Reply>) -> Vec<String> {
    let mut world = begin_with_replies(replies).await;
    read_order(&mut world).await
}

/// Types an order, and returns everything that is printed until it is over.
async fn read_order(world: &mut World) -> Vec<String> {
    let text = "Is the library open?".to_owned();
    let seq = world.tell(Event::Typed { text }).await;
    let mut story = Story::of_typed(seq);
    let mut printed = Vec::new();
    for envelope in world.settle().await {
        printed.extend(story.follow(&Line::Event(envelope)));
    }
    assert!(story.is_over());
    printed.extend(story.find_last_words());
    printed
}

#[tokio::test(start_paused = true)]
async fn an_answer_comes_with_its_sound_and_its_note() {
    let acts = vec![Act::Report("yes", "It opens at noon.")];
    let printed = read_story(vec![Reply::Turn(acts)]).await;

    let expected = [
        "Waking the assistant up.",
        "♪ delivered",
        "Assistant (yes): It opens at noon.",
        "♪ yes",
    ];
    assert_eq!(printed, expected);
}

#[tokio::test(start_paused = true)]
async fn a_question_back_says_how_to_answer() {
    let acts = vec![Act::Report("needs_input", "Which library?")];
    let printed = read_story(vec![Reply::Turn(acts)]).await;

    let question = "Assistant (needs input): Which library?".to_owned();
    assert!(printed.contains(&question), "{printed:?}");
    assert!(
        printed.last().unwrap().contains("gruve-converse say"),
        "{printed:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_kept_order_is_named_by_its_number() {
    let printed = read_story(vec![Reply::Refuse("No model is selected.")]).await;
    let kept = "Kept as order 1.".to_owned();
    assert!(printed.contains(&kept), "{printed:?}");
}

#[tokio::test(start_paused = true)]
async fn an_earlier_question_is_not_repeated() {
    let mut world = begin_with_replies(vec![
        Reply::Turn(vec![Act::Report("holding", "I have three of them.")]),
        Reply::Turn(vec![Act::Report("yes", "It does.")]),
    ])
    .await;
    let waits = |printed: &[String]| printed.last().unwrap().contains("waits for you");
    assert!(waits(&read_order(&mut world).await));
    assert!(!waits(&read_order(&mut world).await));
}

#[tokio::test(start_paused = true)]
async fn a_stopped_order_is_over() {
    let acts = vec![Act::Report("received", "On it."), Act::Stall];
    let mut world = begin_with_replies(vec![Reply::Turn(acts)]).await;
    let seq = world.type_in("Is the library open?").await;
    world.settle().await;
    let command = Command::Stop;
    world.tell(Event::User { command }).await;
    world.settle().await;

    let mut events = world.handle.subscribe(Some(seq - 1)).await.unwrap();
    let mut story = Story::of_typed(seq);
    let snapshot = read_snapshot(&mut events).await;
    for _ in seq..=snapshot.seq {
        story.follow(&events.next().await.unwrap());
    }
    assert!(story.is_over());
}
