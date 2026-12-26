//! Typed orders from the first word to the last sound, with a scripted NeoPi.

mod common;

use std::pin::pin;
use std::time::Duration;

use common::neopi::{Act, Reply, Script, Shared, launcher};
use common::{World, begin_with, find_cues, prepare, read_snapshot};
use gruve_events::{Command, Envelope, Event, KeptWhy, Problem, Rest, Timer};
use tokio::time::sleep;

use Act::{Delegate, Die, Fail, Hang, LoseConnection, Report, Speak, Stall, StopListening};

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
        let events = self.world.settle().await;
        // This fails if NeoPi came to something that is not in its script.
        self.read(|_| ());
        events
    }

    /// Types an order and waits until NeoPi has it.
    async fn begin_order(&mut self, text: &str) {
        let before = self.read(|script| script.prompts.len());
        self.world.type_in(text).await;
        while self.read(|script| script.prompts.len()) == before {
            sleep(Duration::from_millis(10)).await;
        }
    }

    async fn stop(&mut self) {
        let command = Command::Stop;
        self.world.tell(Event::User { command }).await;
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
    let mut scene = play([Reply::Refuse(Duration::ZERO, "No model is selected.")]).await;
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
    scene.stop().await;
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
async fn an_order_that_was_stopped_too_early_lets_the_next_one_through() {
    let mut scene = play([
        Reply::Late(Duration::from_secs(2), vec![Report("yes", "It does.")]),
        Reply::Turn(vec![Report("no", "It does not.")]),
    ])
    .await;
    scene.begin_order("Count to a million.").await;
    scene.stop().await;

    let events = scene.order(ORDER).await;
    let cues = find_cues(&events);
    assert!(!cues.contains(&"say.yes"), "{cues:?}");
    assert_eq!(cues[cues.len() - 2..], ["engine.sent", "say.no"]);
    assert_eq!(scene.read(|script| script.programs), 1);
    let answer = scene.read(|script| script.answers[0].clone());
    assert!(answer.contains("This turn was stopped"), "{answer}");
}

#[tokio::test(start_paused = true)]
async fn a_program_that_does_not_stop_is_replaced() {
    let mut scene = play([
        Reply::Turn(vec![Stall]),
        Reply::Turn(vec![Report("yes", "It does.")]),
    ])
    .await;
    scene.script.lock().unwrap().ignores_stops = true;
    scene.begin_order("Count to a million.").await;
    scene.stop().await;

    let is_down = |event: &Event| matches!(event, Event::AgentDown { .. });
    scene.world.type_in(ORDER).await;
    scene.world.wait_for(is_down).await;
    let events = scene.world.settle().await;
    let kept = Rest::Kept(KeptWhy::NotSent(Problem::Agent));
    assert_eq!(find_rests(&events), [kept]);
    let notices = find_notices(&events);
    assert!(notices.contains("it did not stop"), "{notices}");

    let events = scene.order("Try again").await;
    assert_eq!(find_cues(&events), ["engine.sent", "say.yes"]);
    let what_arrived = scene.read(|script| (script.programs, script.prompts.len()));
    assert_eq!(what_arrived, (2, 2), "the held back prompt was never sent");
}

#[tokio::test(start_paused = true)]
async fn an_order_that_was_withdrawn_behind_a_stop_is_never_sent() {
    let mut scene = play([
        Reply::Turn(vec![Stall]),
        Reply::Turn(vec![Report("yes", "It does.")]),
    ])
    .await;
    scene.begin_order("Count to a million.").await;
    scene.stop().await;
    scene.world.type_in("Count to a billion.").await;
    scene.world.type_in("Never mind.").await;

    let events = scene.order(ORDER).await;
    assert!(find_rests(&events).contains(&Rest::Dropped));
    let prompts = scene.read(|script| script.prompts.clone());
    assert_eq!(prompts.len(), 2);
    assert!(prompts[1].contains(ORDER), "{}", prompts[1]);
}

#[tokio::test(start_paused = true)]
async fn a_program_that_takes_no_commands_is_replaced() {
    // More than fits into the pipe, so that somebody has to read it.
    let long_order = "and ".repeat(1 << 19);
    for (end, order) in [(StopListening, ORDER), (Hang, &long_order)] {
        let mut scene = play([
            Reply::Turn(vec![end]),
            Reply::Turn(vec![Report("yes", "It does.")]),
        ])
        .await;
        scene.begin_order("Count to a million.").await;
        sleep(Duration::from_secs(2)).await;

        let begun = scene.world.type_in(order).await;
        let is_down = |event: &Event| matches!(event, Event::AgentDown { .. });
        let mut events = scene.world.wait_for(is_down).await;
        let begun = events.iter().find(|envelope| envelope.seq == begun);
        let waited = events.last().unwrap().mono_ms - begun.unwrap().mono_ms;
        assert!(waited < 10_000, "{waited} ms");

        events.extend(scene.world.settle().await);
        assert_eq!(find_rests(&events).len(), 2);
        let notices = find_notices(&events);
        assert!(notices.contains("takes no more commands"), "{notices}");

        let events = scene.order("Are you there?").await;
        assert_eq!(find_cues(&events), ["engine.sent", "say.yes"]);
        assert_eq!(scene.read(|script| script.programs), 2);
    }
}

#[tokio::test(start_paused = true)]
async fn a_lost_connection_is_named_as_such() {
    let mut scene = play([Reply::Turn(vec![LoseConnection])]).await;
    let events = scene.order(ORDER).await;

    let kept = Rest::Kept(KeptWhy::NotSent(Problem::Network));
    assert_eq!(find_rests(&events), [kept]);
    assert_eq!(find_cues(&events), ["engine.sent", "error.send"]);
}

#[tokio::test(start_paused = true)]
async fn a_lost_connection_is_named_even_if_the_next_order_comes_in_between() {
    let answer = || Reply::Turn(vec![Report("yes", "It does.")]);
    // The second one says nothing about the order, so the machine asks for a report.
    for next in [vec![answer()], vec![Reply::Nothing, answer()]] {
        let expected_prompts = 1 + next.len();
        let replies = [Reply::Turn(vec![LoseConnection])].into_iter().chain(next);
        let mut scene = play(replies).await;
        scene.begin_order("Count to a million.").await;
        let events = scene.order(ORDER).await;

        assert_eq!(find_cues(&events).last(), Some(&"say.yes"));
        assert_eq!(scene.read(|script| script.prompts.len()), expected_prompts);
        assert_eq!(scene.read(|script| script.programs), 1);

        let kept = Rest::Kept(KeptWhy::NotSent(Problem::Network));
        assert_eq!(find_rests(&events), [kept, Rest::Done]);
    }
}

/// Types an order into a conversation that is busy with something else for a minute as soon as
/// `begins` holds. Returns what it then does with everything that arrived meanwhile.
async fn order_before_a_busy_minute(
    text: &str,
    script: &Shared,
    begins: impl Fn(&Script) -> bool,
) -> Vec<Envelope> {
    let folder = tempfile::tempdir().unwrap();
    let (conversation, handle) = prepare(&folder, launcher(script.clone()));
    // Not a task of its own, so it only runs where this test waits for it.
    let mut running = pin!(conversation.run());
    let text = text.to_owned();
    let order_arrives = async {
        handle.tell(Event::Typed { text }).await;
        while !begins(&script.lock().unwrap()) {
            sleep(Duration::from_millis(10)).await;
        }
        handle.subscribe(None).await.unwrap()
    };
    let mut events = tokio::select! {
        events = order_arrives => events,
        () = &mut running => unreachable!(),
    };
    read_snapshot(&mut events).await;
    sleep(Duration::from_secs(60)).await;

    let mut world = World {
        folder,
        handle,
        running: None,
        events,
    };
    tokio::select! {
        biased;
        events = async {
            // Somebody asks for something else, long after what the assistant's program said.
            world.handle.subscribe(None).await;
            world.settle().await
        } => events,
        () = &mut running => unreachable!(),
    }
}

#[tokio::test(start_paused = true)]
async fn an_answer_in_time_counts_however_busy_the_loop_was() {
    let script = Shared::default();
    let acts = vec![Report("yes", "It does.")];
    script.lock().unwrap().replies = [Reply::Late(Duration::from_secs(1), acts)].into();

    let events =
        order_before_a_busy_minute(ORDER, &script, |script| !script.prompts.is_empty()).await;
    let is_late = |envelope: &Envelope| {
        matches!(
            envelope.event,
            Event::TimerFired {
                timer: Timer::Accept(_),
                ..
            }
        )
    };
    assert!(!events.iter().any(is_late), "{events:?}");
}

/// The old program ended after the moment at which the machine gave it up, and before the loop
/// came to replace it.
#[tokio::test(start_paused = true)]
async fn a_program_that_was_replaced_is_not_heard_any_more() {
    let script = Shared::default();
    let answer = Reply::Turn(vec![Report("no", "I do not know of one.")]);
    script.lock().unwrap().replies = [answer].into();
    script.lock().unwrap().dies_opening = Some(Duration::from_secs(6));

    let order = "Fresh conversation. Is there another library?";
    let is_opening = |script: &Script| script.programs == 1 && script.dies_opening.is_none();
    let events = order_before_a_busy_minute(order, &script, is_opening).await;
    assert_eq!(find_rests(&events), [Rest::Done]);
    assert_eq!(find_cues(&events), ["engine.sent", "say.no"]);
    assert_eq!(script.lock().unwrap().programs, 2);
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
async fn work_and_words_fail_honestly_without_a_scout_and_a_voice() {
    let mut scene = play([
        Reply::Turn(vec![
            Report("received", ""),
            Delegate("Find the opening hours."),
        ]),
        // The machine cannot know that nobody takes the work, so its result wakes the assistant.
        Reply::Turn(vec![
            Speak("I cannot search yet."),
            Report("failed", "No helpers."),
        ]),
        // It learns that nobody heard it.
        Reply::Turn(vec![Report("failed", "No helpers.")]),
    ])
    .await;
    let events = scene.order("Find out when the library opens.").await;

    let second = scene.read(|script| script.prompts[1].clone());
    assert!(second.contains("There are no scouts here"), "{second}");
    let answers = scene.read(|script| script.answers.clone());
    let is_spoken = |it: &String| it.starts_with("Speaking, ");
    assert!(answers.iter().any(is_spoken), "{answers:?}");
    let notices = find_notices(&events);
    assert!(notices.contains("I cannot search yet."), "{notices}");
    assert_eq!(
        find_cues(&events),
        [
            "engine.sent",
            "say.received",
            "error.action",
            "say.failed",
            "say.failed"
        ]
    );
    let third = scene.read(|script| script.prompts[2].clone());
    assert!(third.contains("speech failed"), "{third}");
    assert_eq!(find_rests(&events), [Rest::Done]);
}
