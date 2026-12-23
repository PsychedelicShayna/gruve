//! What the loop does with events, effects and time. The tests say themselves what an assistant
//! would report.

mod common;

use std::pin::pin;
use std::time::Duration;

use common::{begin, read_snapshot};
use gruve_converse::Conversation;
use gruve_events::{
    CallId, Command, Envelope, Event, KeptWhy, Kind, Line, Outcome, Problem, PromptId, Purpose,
    Report, Rest, State, Timer, Tool, UttId, WorkerId,
};
use gruve_journal::{Journal, Order};
use tokio::time::advance;

const ORDER: &str = "Is the library open on Sundays?";

fn call(name: &str, tool: Tool) -> Event {
    Event::ToolCall {
        call: CallId(name.to_owned()),
        tool,
    }
}

fn received() -> Tool {
    Tool::Report(Report {
        state: State::Received,
        note: "On it.".to_owned(),
    })
}

fn is_kept(event: &Event) -> bool {
    matches!(
        event,
        Event::UttRest {
            rest: Rest::Kept(_),
            ..
        }
    )
}

fn is_timer(event: &Event) -> bool {
    matches!(event, Event::TimerFired { .. })
}

#[tokio::test(start_paused = true)]
async fn every_event_has_a_number_and_a_cause() {
    let mut world = begin().await;
    let typed = world.type_in(ORDER).await;

    let events = world
        .wait_for(|event| {
            matches!(
                event,
                Event::Notice {
                    problem: Some(_),
                    ..
                }
            )
        })
        .await;
    let numbers: Vec<_> = events.iter().map(|envelope| envelope.seq).collect();
    assert_eq!(numbers, (1..=events.len() as u64).collect::<Vec<_>>());

    assert!(events[1..].iter().all(|envelope| envelope.cause.is_some()));

    // The journal says the same.
    let state = world.folder.path().join("state");
    let journal = Journal::open(&state, &world.folder.path().join("run")).unwrap();
    let saved = journal.history().unwrap();
    assert_eq!(saved, events);

    let cause_of = |wanted: &str| {
        let is_wanted = |envelope: &&Envelope| {
            serde_json::to_value(envelope).unwrap()["event"]["type"] == wanted
        };
        events.iter().find(is_wanted).unwrap().cause
    };
    let judged = events
        .iter()
        .find(|envelope| matches!(envelope.event, Event::JudgeFailed { .. }))
        .unwrap();
    assert_eq!(cause_of("typed"), None);
    assert_eq!(cause_of("utt.began"), Some(typed));
    assert_eq!(cause_of("judge.failed"), Some(typed));
    assert_eq!(cause_of("agent.down"), Some(judged.seq));
}

#[tokio::test(start_paused = true)]
async fn an_order_that_cannot_be_sent_is_kept_and_can_be_chosen() {
    let mut world = begin().await;
    world.type_in(ORDER).await;
    world.wait_for(is_kept).await;

    let mut events = world.handle.subscribe(None).await.unwrap();
    let snapshot = read_snapshot(&mut events).await;
    assert_eq!(snapshot.kept.len(), 1);
    assert_eq!(snapshot.kept[0].text, ORDER);
    assert_eq!(snapshot.kept[0].why, KeptWhy::NotSent(Problem::Agent));

    // It is on disk too, with its words.
    let orders = world.folder.path().join("state/orders");
    let folder = std::fs::read_dir(&orders).unwrap().next().unwrap().unwrap();
    let saved = std::fs::read(folder.path().join("order.json")).unwrap();
    let saved: Order = serde_json::from_slice(&saved).unwrap();
    assert_eq!(saved.typed.as_deref(), Some(ORDER));
    assert_eq!(saved.rest, Some(Rest::Kept(snapshot.kept[0].why)));

    let utt = snapshot.kept[0].utt;
    world.tell(Event::KeptChosen { utt, send: false }).await;
    let mut events = world.handle.subscribe(None).await.unwrap();
    assert_eq!(read_snapshot(&mut events).await.kept, []);
    assert_eq!(std::fs::read_dir(&orders).unwrap().count(), 0);
}

#[tokio::test(start_paused = true)]
async fn timers_fire_when_they_are_due() {
    let mut world = begin().await;
    world.tell(Event::AgentUp).await;
    world.type_in(ORDER).await;

    // Nobody accepts the prompt.
    let mut events = world.wait_for(is_timer).await;
    let first = events.pop().unwrap();
    let sent_by = events
        .iter()
        .find(|envelope| matches!(envelope.event, Event::JudgeFailed { .. }));
    assert_eq!(first.cause, sent_by.map(|envelope| envelope.seq));
    let second = world.wait_for(is_timer).await.pop().unwrap();
    let accept = Timer::Accept(PromptId(1));
    for fired in [&first, &second] {
        assert!(matches!(fired.event, Event::TimerFired { timer, .. } if timer == accept));
    }
    assert_eq!(second.cause, Some(first.seq));
    assert_eq!(second.mono_ms - first.mono_ms, 25_000);

    let kept = world.wait_for(is_kept).await.pop().unwrap();
    assert_eq!(
        kept.event,
        Event::UttRest {
            utt: UttId(1),
            rest: Rest::Kept(KeptWhy::MaybeSent)
        }
    );
}

/// Tells a conversation that is too busy to look that its prompt was accepted: some time after
/// the prompt, and some time before it looks again. Returns whether a timer came first.
async fn accept_while_it_is_busy(before: Duration, after: Duration) -> bool {
    let folder = tempfile::tempdir().unwrap();
    let journal = Journal::open(&folder.path().join("state"), &folder.path().join("run")).unwrap();
    let (conversation, handle) = Conversation::new(journal);
    // Not a task of its own, so it only runs where this test waits for it.
    let mut running = pin!(conversation.run());
    let text = ORDER.to_owned();
    let prepare = async {
        handle.tell(Event::AgentUp).await;
        handle.tell(Event::Typed { text }).await;
        handle.subscribe(None).await.unwrap()
    };
    let mut events = tokio::select! {
        events = prepare => events,
        () = &mut running => unreachable!(),
    };
    read_snapshot(&mut events).await;

    advance(before).await;
    let prompt = PromptId(1);
    let mut accept = pin!(handle.tell(Event::PromptAccepted { prompt }));
    tokio::select! {
        biased;
        _ = &mut accept => unreachable!(),
        () = std::future::ready(()) => {}
    }
    advance(after).await;
    tokio::select! {
        _ = accept => {}
        () = running => unreachable!(),
    }
    let Some(Line::Event(first)) = events.next().await else {
        unreachable!()
    };
    is_timer(&first.event)
}

#[tokio::test(start_paused = true)]
async fn what_came_first_goes_first_however_busy_it_was() {
    let (soon, late) = (Duration::from_secs(1), Duration::from_secs(60));
    assert!(!accept_while_it_is_busy(soon, late).await);
    assert!(accept_while_it_is_busy(late, soon).await);
}

/// An order that the assistant has taken and understood.
async fn begin_turn() -> common::World {
    let world = begin().await;
    world.tell(Event::AgentUp).await;
    world.type_in(ORDER).await;
    let prompt = PromptId(1);
    world.tell(Event::PromptAccepted { prompt }).await;
    world.tell(Event::TurnStarted).await;
    world.tell(call("first", received())).await;
    world
}

#[tokio::test(start_paused = true)]
async fn work_fails_at_once_while_there_are_no_workers() {
    let mut world = begin_turn().await;
    let delegate = Tool::Delegate {
        task: "Find the opening hours.".to_owned(),
        kind: Some(Kind::Scout),
        steps: Vec::new(),
        worker: None,
        folder: None,
        stop: false,
    };
    let asked = world.tell(call("second", delegate)).await;

    let done = world
        .wait_for(|event| matches!(event, Event::WorkerDone { .. }))
        .await
        .pop()
        .unwrap();
    assert_eq!(done.cause, Some(asked));
    assert_eq!(
        done.event,
        Event::WorkerDone {
            worker: WorkerId(1),
            outcome: Outcome::Failed,
            report: "There are no workers yet".to_owned(),
            aloud: None,
        }
    );
}

#[tokio::test(start_paused = true)]
async fn words_are_shown_at_once_while_there_is_no_voice() {
    let mut world = begin_turn().await;
    let speak = Tool::Speak {
        text: "It opens at noon.".to_owned(),
        worker: None,
        purpose: Purpose::Answer,
    };
    let asked = world.tell(call("second", speak)).await;

    let events = world
        .wait_for(|event| {
            matches!(
                event,
                Event::Notice {
                    problem: Some(_),
                    ..
                }
            )
        })
        .await;
    let has_waited = events
        .iter()
        .any(|envelope| envelope.seq > asked && is_timer(&envelope.event));
    assert!(!has_waited);
    let Event::Notice { text, problem, .. } = &events.last().unwrap().event else {
        unreachable!()
    };
    assert!(text.contains("It opens at noon."), "{text}");
    assert_eq!(*problem, Some(Problem::Voice));
}

#[tokio::test(start_paused = true)]
async fn a_full_disk_is_told_once_per_order() {
    let mut world = begin().await;
    // Every write fails from here on, as on a full disk: where the folder was is now a file.
    let state = world.folder.path().join("state");
    std::fs::remove_dir_all(&state).unwrap();
    std::fs::write(&state, "").unwrap();

    for _ in 0..2 {
        world.type_in(ORDER).await;
        world.wait_for(is_kept).await;
    }
    let mut events = world.handle.subscribe(Some(0)).await.unwrap();
    assert_eq!(read_snapshot(&mut events).await.kept.len(), 2);
    let command = Command::TryAgain;
    world.tell(Event::User { command }).await;
    world.handle.end().await;

    let mut told = 0;
    while let Some(line) = events.next().await {
        let line = serde_json::to_value(&line).unwrap();
        told += usize::from(line["event"]["problem"] == "disk");
    }
    assert_eq!(told, 3);
}

#[tokio::test(start_paused = true)]
async fn off_is_about_the_ear_and_leaves_the_rest_alone() {
    let mut world = begin().await;
    let command = Command::Off;
    world.tell(Event::User { command }).await;
    world.type_in(ORDER).await;
    world.wait_for(is_kept).await;
}

#[tokio::test(start_paused = true)]
async fn after_the_end_nothing_comes_any_more() {
    let mut world = begin().await;
    world.handle.end().await;
    assert_eq!(world.events.next().await, None);
    let text = ORDER.to_owned();
    assert_eq!(world.handle.tell(Event::Typed { text }).await, None);
}
