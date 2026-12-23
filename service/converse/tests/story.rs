//! What a person reads who types an order.

mod common;

use std::time::Duration;

use common::neopi::{Act, Reply, Shared, launcher};
use common::{World, begin_with, read_snapshot};
use gruve_converse::{NotKept, Story};
use gruve_events::{Command, Event, UttId};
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
    read_from(world, "Is the library open?", None).await
}

/// The same, and says something else once the order is under way.
async fn read_from(world: &mut World, text: &str, then: Option<Event>) -> Vec<String> {
    let mut events = world.handle.subscribe(None).await.unwrap();
    read_snapshot(&mut events).await;
    let mut story = Story::begun_by(world.type_in(text).await);
    if let Some(then) = then {
        world.settle().await;
        world.tell(then).await;
    }

    let mut printed = Vec::new();
    loop {
        if let Ok(line) = timeout(QUIET, events.next()).await {
            printed.extend(story.follow(&line.unwrap()));
            continue;
        }
        let status = world.handle.ask_status().await.unwrap();
        if !status.is_waiting && story.has_reached(status.snapshot.seq) {
            break;
        }
    }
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
    let printed = read_story(vec![Reply::Refuse(Duration::ZERO, "No model is selected.")]).await;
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

fn begin_and(end: Act) -> Vec<Reply> {
    vec![Reply::Turn(vec![Act::Report("received", "On it."), end])]
}

#[tokio::test(start_paused = true)]
async fn an_order_that_stalls_is_over_at_last() {
    // The program still answers after the first, and no longer after the second.
    for end in [Act::Stall, Act::Hang] {
        let printed = read_story(begin_and(end)).await;
        let kept = "Kept as order 1.".to_owned();
        assert!(printed.contains(&kept), "{printed:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_reminder_that_is_refused_is_the_end() {
    let words = "You have reached your usage limit.";
    let refusal = Reply::Refuse(QUIET * 2, words);
    let printed = read_story(vec![Reply::Turn(vec![]), refusal]).await;
    assert_eq!(printed.last().unwrap(), "♪ error: did not arrive");
}

#[tokio::test(start_paused = true)]
async fn a_reminder_is_waited_for_while_something_older_is_held() {
    let mut world = begin_with_replies(vec![
        Reply::Turn(vec![Act::Report("holding", "I have three of them.")]),
        Reply::Turn(vec![]),
        Reply::Late(Duration::from_secs(4), vec![Act::Report("yes", "It does.")]),
    ])
    .await;
    read_order(&mut world).await;
    let printed = read_order(&mut world).await;
    assert_eq!(printed.last().unwrap(), "♪ yes");
}

#[tokio::test(start_paused = true)]
async fn only_a_kept_order_can_be_chosen() {
    let mut world = begin_with_replies(vec![
        Reply::Refuse(Duration::ZERO, "No model is selected."),
        Reply::Late(Duration::from_secs(4), vec![Act::Report("yes", "It does.")]),
        Reply::Turn(vec![Act::Report("no", "It does not.")]),
    ])
    .await;
    read_order(&mut world).await;
    let unknown = UttId(7);
    let refused = world.handle.choose_kept(unknown, true).await;
    assert_eq!(refused, Some(Err(NotKept(unknown))));

    // It waits until the assistant has the other one, and is taken nevertheless.
    world.type_in("And on Sundays?").await;
    let chosen = world.handle.choose_kept(UttId(1), true).await;
    assert!(matches!(chosen, Some(Ok(_))), "{chosen:?}");
    let again = world.handle.choose_kept(UttId(1), true).await;
    assert_eq!(again, Some(Err(NotKept(UttId(1)))));
}

#[tokio::test(start_paused = true)]
async fn a_stopped_order_is_over_however_it_was_stopped() {
    let command = Command::Stop;
    let text = "stop".to_owned();
    for stop in [Event::User { command }, Event::Typed { text }] {
        let mut world = begin_with_replies(begin_and(Act::Stall)).await;
        let printed = read_from(&mut world, "Is the library open?", Some(stop)).await;
        assert_eq!(printed.last().unwrap(), "♪ stopped");
    }
}

#[tokio::test(start_paused = true)]
async fn a_stop_is_over_when_the_program_has_stopped_or_is_given_up() {
    let script = Shared::default();
    script.lock().unwrap().replies = begin_and(Act::Stall).into();
    script.lock().unwrap().ignores_stops = true;
    let mut world = begin_with(launcher(script)).await;

    let command = Command::Stop;
    let stop = Some(Event::User { command });
    let printed = read_from(&mut world, "Is the library open?", stop).await;
    let explanation = "it did not stop when it was told to.";
    assert!(
        printed.iter().any(|line| line.ends_with(explanation)),
        "{printed:?}"
    );
    assert_eq!(
        printed.last().unwrap(),
        "♪ error: microphone or engine gone"
    );
}

#[tokio::test(start_paused = true)]
async fn another_try_is_followed_to_its_answer() {
    let mut world = begin_with_replies(vec![
        Reply::Refuse(Duration::ZERO, "No model is selected."),
        Reply::Late(Duration::from_secs(4), vec![Act::Report("yes", "It does.")]),
    ])
    .await;
    read_order(&mut world).await;
    let printed = read_from(&mut world, "try again", None).await;
    assert_eq!(printed.last().unwrap(), "♪ yes");
}
