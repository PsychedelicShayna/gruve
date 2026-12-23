//! Typed orders from the first word to the last sound, with a scripted NeoPi.

mod common;

use std::time::Duration;

use common::neopi::{Act, Reply, Script, Shared, launcher};
use common::{World, begin_with, find_cues};
use gruve_events::{Command, Envelope, Event, KeptWhy, Problem, Rest};

use Act::{Delegate, Die, Fail, Report, Speak, Stall};

const ORDER: &str = "Is the library open on Sundays?";

struct Scene {
    world: World,
    script: Shared,
}

async fn play(replies: impl IntoIterator<Item = Reply>) -> Scene {
    let script = Shared::default();
    script.lock().unwrap().replies = replies.into_iter().collect();
    let world = begin_with(launcher(script.clone())).await;
    Scene { world, script }
}

impl Scene {
    /// Types an order and waits until nothing more happens.
    async fn order(&mut self, text: &str) -> Vec<Envelope> {
        self.world.type_in(text).await;
        self.world.settle().await
    }

    fn read<T>(&self, look: impl Fn(&Script) -> T) -> T {
        look(&self.script.lock().unwrap())
    }
}

/// Where utterances came to rest, in order.
fn find_rests(events: &[Envelope]) -> Vec<Rest> {
    events
        .iter()
        .filter_map(|envelope| match envelope.event {
            Event::UttRest { rest, .. } => Some(rest),
            _ => None,
        })
        .collect()
}

fn find_notices(events: &[Envelope]) -> String {
    events
        .iter()
        .filter_map(|envelope| match &envelope.event {
            Event::Notice { text, .. } => Some(format!("{text}\n")),
            _ => None,
        })
        .collect()
}

#[tokio::test(start_paused = true)]
async fn a_question_is_answered_with_one_sound() {
    let mut scene = play([Reply::Turn(vec![Report("yes", "It opens at noon.")])]).await;
    let events = scene.order(ORDER).await;

    assert_eq!(find_cues(&events), ["engine.sent", "say.yes"]);
    assert_eq!(find_rests(&events), [Rest::Done]);
    let prompt = scene.read(|script| script.prompts[0].clone());
    assert!(
        prompt.starts_with("[gruve order 1]\nbegan: typed\n"),
        "{prompt}"
    );
    assert!(prompt.contains(ORDER), "{prompt}");
}

#[tokio::test(start_paused = true)]
async fn a_sound_names_the_event_that_asked_for_it() {
    let mut scene = play([Reply::Turn(vec![Report("yes", "It does.")])]).await;
    let events = scene.order(ORDER).await;

    let find = |wanted: fn(&Event) -> bool| {
        events
            .iter()
            .find(|envelope| wanted(&envelope.event))
            .unwrap()
    };
    let accepted = find(|event| matches!(event, Event::PromptAccepted { .. }));
    let first_sound = find(|event| matches!(event, Event::CuePlayed { .. }));
    assert_eq!(first_sound.cause, Some(accepted.seq));
}

#[tokio::test(start_paused = true)]
async fn received_and_then_complete() {
    let acts = vec![Report("received", "On it."), Report("complete", "Done.")];
    let mut scene = play([Reply::Turn(acts)]).await;
    let events = scene.order("Note that the library is closed.").await;

    let cues = ["engine.sent", "say.received", "say.complete"];
    assert_eq!(find_cues(&events), cues);
    assert_eq!(find_rests(&events), [Rest::Done]);
}

#[tokio::test(start_paused = true)]
async fn a_refusal_of_the_assistant() {
    let mut scene = play([Reply::Turn(vec![Report("declined", "I cannot do that.")])]).await;
    let events = scene.order("Switch yourself to another model.").await;
    assert_eq!(find_cues(&events), ["engine.sent", "say.declined"]);
}

#[tokio::test(start_paused = true)]
async fn a_missing_report_is_asked_for() {
    let mut scene = play([
        Reply::Turn(vec![]),
        Reply::Turn(vec![Report("complete", "Done.")]),
    ])
    .await;
    let events = scene.order(ORDER).await;

    assert_eq!(find_cues(&events), ["engine.sent", "say.complete"]);
    let reminder = scene.read(|script| script.prompts[1].clone());
    assert!(
        reminder.contains("your turn ended and they learned nothing"),
        "{reminder}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_report_that_never_comes_ends_with_a_soft_note() {
    let mut scene = play([Reply::Turn(vec![]), Reply::Turn(vec![])]).await;
    let events = scene.order(ORDER).await;
    assert_eq!(find_cues(&events), ["engine.sent", "say.attention"]);
}

#[tokio::test(start_paused = true)]
async fn a_provider_out_of_usage_keeps_the_order_for_another_try() {
    let mut scene = play([
        Reply::Turn(vec![Fail(429, "You have reached your usage limit.")]),
        Reply::Turn(vec![Report("yes", "It does.")]),
    ])
    .await;

    let events = scene.order(ORDER).await;
    assert_eq!(find_cues(&events), ["engine.sent", "error.send"]);
    let kept = Rest::Kept(KeptWhy::NotSent(Problem::Usage));
    assert_eq!(find_rests(&events), [kept]);

    let events = scene.order("Try again").await;
    assert_eq!(find_cues(&events), ["engine.sent", "say.yes"]);
    assert_eq!(find_rests(&events), [Rest::Done, Rest::Done]);
    assert!(scene.read(|script| script.prompts[1].contains(ORDER)));
}

#[tokio::test(start_paused = true)]
async fn a_refused_prompt_keeps_the_order() {
    let mut scene = play([Reply::Refuse("No model is selected.")]).await;
    let events = scene.order(ORDER).await;

    assert_eq!(find_cues(&events), ["error.send"]);
    let kept = Rest::Kept(KeptWhy::NotSent(Problem::Agent));
    assert_eq!(find_rests(&events), [kept]);
}

#[tokio::test(start_paused = true)]
async fn a_late_acceptance_still_counts() {
    let acts = vec![Report("yes", "It does.")];
    let mut scene = play([Reply::Late(Duration::from_secs(40), acts)]).await;
    scene.world.type_in(ORDER).await;

    let is_heard = |wanted: &'static str| move |event: &Event| matches!(event, Event::CuePlayed { cue } if cue.name() == wanted);
    let mut events = scene.world.wait_for(is_heard("error.send")).await;
    assert_eq!(find_rests(&events), [Rest::Kept(KeptWhy::MaybeSent)]);
    events.extend(scene.world.wait_for(is_heard("say.yes")).await);

    let mut cues = find_cues(&events);
    cues.dedup();
    let expected = ["engine.working", "error.send", "engine.sent", "say.yes"];
    assert_eq!(cues, expected);
    assert_eq!(scene.read(|script| script.prompts.len()), 1);
}

#[tokio::test(start_paused = true)]
async fn a_program_that_dies_is_started_again_for_the_next_order() {
    let mut scene = play([
        Reply::Turn(vec![Report("received", "On it."), Die]),
        Reply::Turn(vec![Report("yes", "I am back.")]),
    ])
    .await;

    let events = scene.order(ORDER).await;
    let cues = ["engine.sent", "say.received", "error.engine"];
    assert_eq!(find_cues(&events), cues);
    let notices = find_notices(&events);
    assert!(
        notices.contains("The assistant's program ended"),
        "{notices}"
    );
    assert_eq!(scene.read(|script| script.programs), 1);

    let events = scene.order("Are you there?").await;
    assert_eq!(find_cues(&events), ["engine.sent", "say.yes"]);
    assert_eq!(scene.read(|script| script.programs), 2);
}

#[tokio::test(start_paused = true)]
async fn a_turn_that_stalls_is_given_up() {
    let mut scene = play([
        Reply::Turn(vec![Report("received", "On it."), Stall]),
        Reply::Turn(vec![Report("complete", "Done.")]),
    ])
    .await;
    scene.world.type_in(ORDER).await;
    let events = scene
        .world
        .wait_for(|event| matches!(event, Event::UttRest { .. }))
        .await;

    let kept = Rest::Kept(KeptWhy::NotSent(Problem::Timeout));
    assert_eq!(find_rests(&events), [kept]);
    let waited = events.last().unwrap().mono_ms - events[0].mono_ms;
    assert!((90_000..200_000).contains(&waited), "{waited} ms");
    scene.world.settle().await;

    let events = scene.order("try again").await;
    assert_eq!(find_cues(&events), ["engine.sent", "say.complete"]);
}

#[tokio::test(start_paused = true)]
async fn stop_ends_the_turn_and_nothing_of_it_comes_through() {
    let mut scene = play([
        Reply::Turn(vec![Report("received", "On it."), Stall]),
        Reply::Turn(vec![Report("yes", "It does.")]),
    ])
    .await;
    scene.world.type_in("Count to a million.").await;
    scene
        .world
        .wait_for(|event| matches!(event, Event::CuePlayed { cue } if cue.name() == "say.received"))
        .await;

    // The next order follows at once, while NeoPi still ends the first turn.
    let stop = Event::User {
        command: Command::Stop,
    };
    scene.world.tell(stop).await;
    let events = scene.order(ORDER).await;

    assert_eq!(
        find_cues(&events),
        ["say.cancelled", "engine.sent", "say.yes"]
    );
    let turns = events
        .iter()
        .filter(|envelope| matches!(envelope.event, Event::TurnEnded { .. }))
        .count();
    assert_eq!(turns, 1, "only the second turn ends audibly");
}

#[tokio::test(start_paused = true)]
async fn a_fresh_conversation_can_begin_with_an_order() {
    let mut scene = play([
        Reply::Turn(vec![Report("yes", "It does.")]),
        Reply::Turn(vec![Report("no", "I do not know of one.")]),
    ])
    .await;
    scene.order(ORDER).await;

    let events = scene
        .order("Fresh conversation. Is there another library?")
        .await;
    assert_eq!(find_cues(&events), ["engine.sent", "say.no"]);
    assert_eq!(scene.read(|script| script.fresh_conversations), 1);
    let prompt = scene.read(|script| script.prompts[1].clone());
    assert!(prompt.contains("\nIs there another library?"), "{prompt}");
}

#[tokio::test(start_paused = true)]
async fn work_and_words_fail_honestly_while_they_do_not_exist() {
    let mut scene = play([
        Reply::Turn(vec![
            Report("received", "On it."),
            Delegate("Find the opening hours."),
        ]),
        Reply::Turn(vec![
            Speak("I have no workers."),
            Report("failed", "No workers."),
        ]),
        Reply::Turn(vec![Report("failed", "No workers.")]),
    ])
    .await;
    let events = scene.order("Find out when the library opens.").await;

    let news = scene.read(|script| script.prompts[1].clone());
    assert!(news.contains("w1 failed"), "{news}");
    assert!(news.contains("> There are no workers yet"), "{news}");
    let notices = find_notices(&events);
    assert!(notices.contains("I have no workers."), "{notices}");
    let cues = find_cues(&events);
    assert!(cues.contains(&"error.action"), "{cues:?}");
    assert!(cues.contains(&"say.failed"), "{cues:?}");
}
