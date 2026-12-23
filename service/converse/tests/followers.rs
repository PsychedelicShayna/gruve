//! Following a conversation.

mod common;

use common::{begin, read_snapshot};
use gruve_events::{Event, Line};

/// More than a subscriber may fall behind.
const TOO_MANY: u64 = 300;

#[tokio::test(start_paused = true)]
async fn after_a_number_come_the_events_since_then() {
    let world = begin().await;
    for _ in 0..5 {
        world.tell(Event::AgentAlive).await;
    }

    let mut events = world.handle.subscribe(Some(2)).await.unwrap();
    assert_eq!(read_snapshot(&mut events).await.seq, 5);
    world.tell(Event::AgentUp).await;
    for expected in 3..=6 {
        let Some(Line::Event(envelope)) = events.next().await else {
            panic!("no event {expected}")
        };
        assert_eq!(envelope.seq, expected);
    }
}

#[tokio::test(start_paused = true)]
async fn a_number_too_long_ago_gives_only_the_snapshot() {
    let world = begin().await;
    for _ in 0..TOO_MANY {
        world.tell(Event::AgentAlive).await;
    }

    let mut events = world.handle.subscribe(Some(2)).await.unwrap();
    assert_eq!(read_snapshot(&mut events).await.seq, TOO_MANY);
    let next = world.tell(Event::AgentAlive).await;
    let line = events.next().await;
    assert!(
        matches!(&line, Some(Line::Event(envelope)) if envelope.seq == next),
        "{line:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn who_falls_behind_gets_a_new_snapshot() {
    let mut world = begin().await;
    for _ in 0..TOO_MANY {
        world.tell(Event::AgentAlive).await;
    }

    assert_eq!(read_snapshot(&mut world.events).await.seq, TOO_MANY);
    world.tell(Event::AgentAlive).await;
    assert_eq!(world.next().await.seq, TOO_MANY + 1);
}

#[tokio::test(start_paused = true)]
async fn who_falls_behind_can_stop_waiting_for_the_snapshot() {
    let mut world = begin().await;
    for _ in 0..TOO_MANY {
        world.tell(Event::AgentAlive).await;
    }

    // One look, before the conversation has had time to answer.
    tokio::select! {
        biased;
        line = world.events.next() => panic!("too early: {line:?}"),
        () = std::future::ready(()) => {}
    }
    assert_eq!(read_snapshot(&mut world.events).await.seq, TOO_MANY);
}
