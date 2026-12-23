//! What a person reads who types an order.

mod common;

use std::time::Duration;

use common::neopi::{Act, Reply, Shared, launcher};
use common::{World, begin_with};
use gruve_converse::Story;
use gruve_events::{Command, Event};
use tokio::time::timeout;

/// As in the command.
const QUIET: Duration = Duration::from_secs(2);

async fn begin_with_replies(replies: Vec<Reply>) -> World {
    let script = Shared::default();
    script.lock().unwrap().replies = replies.into();
    begin_with(launcher(script)).await
}

async fn read_story(replies: Vec<Reply>) -> Vec<String> {
    let mut world = begin_with_replies(replies).await;
    read_order(&mut world).await
}

/// Does what `say` does: types an order, and returns everything that is printed until the
/// service says that nothing more will happen.
async fn read_order(world: &mut World) -> Vec<String> {
    let seq = world.type_in("Is the library open?").await;
    read_from(world, seq).await
}

async fn read_from(world: &mut World, seq: u64) -> Vec<String> {
    let mut events = world.handle.subscribe(Some(seq - 1)).await.unwrap();
    let mut story = Story::begun_by(seq);
    let mut printed = Vec::new();
    loop {
        match timeout(QUIET, events.next()).await {
            Ok(line) => printed.extend(story.follow(&line.unwrap())),
            Err(_) if world.handle.ask_status().await.unwrap().is_at_rest() => break,
            Err(_) => {}
        }
    }
    assert!(!story.is_about_nothing());
    printed.extend(story.find_last_words().map(str::to_owned));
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

fn begin_and_stall() -> Vec<Reply> {
    let acts = vec![Act::Report("received", "On it."), Act::Stall];
    vec![Reply::Turn(acts)]
}

#[tokio::test(start_paused = true)]
async fn an_order_that_stalls_is_over_at_last() {
    let printed = read_story(begin_and_stall()).await;
    assert!(
        printed.contains(&"Kept as order 1.".to_owned()),
        "{printed:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_stopped_order_is_over_however_it_was_stopped() {
    let command = Command::Stop;
    let text = "stop".to_owned();
    for stop in [Event::User { command }, Event::Typed { text }] {
        let mut world = begin_with_replies(begin_and_stall()).await;
        let seq = world.type_in("Is the library open?").await;
        world.settle().await;
        world.tell(stop).await;
        let printed = read_from(&mut world, seq).await;
        assert_eq!(printed.last().unwrap(), "♪ stopped");
    }
}

#[tokio::test(start_paused = true)]
async fn another_try_is_followed_to_its_answer() {
    let mut world = begin_with_replies(vec![
        Reply::Refuse("No model is selected."),
        Reply::Late(Duration::from_secs(4), vec![Act::Report("yes", "It does.")]),
    ])
    .await;
    read_order(&mut world).await;
    let seq = world.type_in("try again").await;
    let printed = read_from(&mut world, seq).await;
    assert_eq!(printed.last().unwrap(), "♪ yes");
}
