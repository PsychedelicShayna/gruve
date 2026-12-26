//! Spoken orders while this PC can play something itself. The music, the listener and NeoPi follow a
//! script.

mod common;

use std::time::Duration;

use common::music::Music;
use common::neopi::{Act, Reply, Shared, launcher};
use common::room::{Room, Whole};
use common::{World, begin_with_help};
use gruve_events::{EarState, Effect, Envelope, Event, KeptWhy, Problem, Rest, UttId, Witness};
use tokio::time::sleep;

const SENTENCE: &str = "Is the library open?";
/// Only the whole recording has the last words.
const ORDER: &str = "Is the library open on Sundays?";

async fn begin(music: &Music) -> (World, Room, Shared) {
    let script = Shared::default();
    let answer = Act::Report("yes", "Until six.");
    script.lock().unwrap().replies = [Reply::Turn(vec![answer])].into();
    let room = Room::default();
    let launch = launcher(script.clone());
    let mut world = begin_with_help(launch, room.launcher(), music.helpers()).await;
    let is_asleep = |event: &Event| {
        let state = EarState::Asleep;
        matches!(event, Event::Ear { state: it, .. } if *it == state)
    };
    world.wait_for(is_asleep).await;
    (world, room, script)
}

async fn press(world: &World) {
    world.tell(Event::KeyTalk { down: true }).await;
    sleep(Duration::from_secs(1)).await;
}

async fn wait_for_rest(world: &mut World) -> (Vec<Envelope>, Rest) {
    let is_rest = |event: &Event| matches!(event, Event::UttRest { .. });
    let events = world.wait_for(is_rest).await;
    let rest = events.iter().rev().find_map(|it| match it.event {
        Event::UttRest { rest, .. } => Some(rest),
        _ => None,
    });
    (events, rest.unwrap())
}

fn list_witnesses(events: &[Envelope]) -> Vec<Witness> {
    let witness = |it: &Envelope| match it.event {
        Event::TextSegment { witness, .. } => Some(witness),
        _ => None,
    };
    events.iter().filter_map(witness).collect()
}

/// The key pauses the music. After that, nobody but the person can have said the words.
#[tokio::test(start_paused = true)]
async fn words_that_were_said_in_silence_go_out() {
    let music = Music::new(true);
    let (mut world, room, script) = begin(&music).await;
    room.answer_wholes(vec![Whole::Text(ORDER); 2]);
    press(&world).await;
    assert_eq!(music.list_orders(), [Effect::PauseMedia]);
    room.say(SENTENCE).await;
    press(&world).await;

    let (events, rest) = wait_for_rest(&mut world).await;
    assert_eq!(list_witnesses(&events), [Witness::Clear]);
    assert_eq!(rest, Rest::Done);
    assert!(script.lock().unwrap().prompts[0].contains(ORDER));
    world.settle().await;
    let orders = [Effect::PauseMedia, Effect::ResumeMedia];
    assert_eq!(music.list_orders(), orders);
}

#[tokio::test(start_paused = true)]
async fn words_that_a_video_may_have_said_are_kept() {
    let music = Music::new(false);
    let (mut world, room, script) = begin(&music).await;
    room.answer_wholes(vec![Whole::Text(ORDER); 2]);
    press(&world).await;
    // It begins by itself, or belongs to a player that cannot be paused.
    let video = async {
        sleep(Duration::from_secs(1)).await;
        music.play(true);
    };
    tokio::join!(room.say(SENTENCE), video);
    press(&world).await;

    let (events, rest) = wait_for_rest(&mut world).await;
    assert_eq!(list_witnesses(&events), [Witness::Unknown]);
    let why = KeptWhy::Transcribe(Problem::Recognition);
    assert_eq!(rest, Rest::Kept(why));
    assert!(script.lock().unwrap().prompts.is_empty());
}

#[tokio::test(start_paused = true)]
async fn silence_from_before_a_restart_still_counts() {
    let music = Music::new(false);
    let (world, room, script) = begin(&music).await;
    press(&world).await;
    // Its words are only recognised after the restart.
    room.sound(None, Duration::from_secs(2)).await;
    sleep(Duration::from_secs(1)).await;

    room.crash();
    let launch = launcher(script.clone());
    let louder = Music::new(true);
    let (mut world, _) = world
        .crash_with_help(launch, room.launcher(), louder.helpers())
        .await;
    let answers = [SENTENCE, ORDER].map(Whole::Text);
    room.answer_wholes(answers);
    let (utt, send) = (UttId(1), true);
    world.tell(Event::KeptChosen { utt, send }).await;
    let (events, rest) = wait_for_rest(&mut world).await;
    assert_eq!(list_witnesses(&events), [Witness::Clear]);
    assert_eq!(rest, Rest::Done);
    assert!(script.lock().unwrap().prompts[0].contains(ORDER));
}

#[tokio::test(start_paused = true)]
async fn the_music_goes_on_if_gruve_is_switched_off_meanwhile() {
    let music = Music::new(true);
    let (world, _room, _script) = begin(&music).await;
    press(&world).await;
    assert_eq!(music.list_orders(), [Effect::PauseMedia]);

    world.handle.end().await;
    let orders = [Effect::PauseMedia, Effect::ResumeMedia];
    assert_eq!(music.list_orders(), orders);
}

/// GRUVE dies in the middle of the second sentence, and the order is sent again.
async fn send_after_cut(has_video: bool) -> (Rest, usize) {
    let music = Music::new(false);
    let (world, room, script) = begin(&music).await;
    press(&world).await;
    room.say("Is the library").await;
    let speaker = room.clone();
    tokio::spawn(async move { speaker.say("open on Sundays?").await });
    sleep(Duration::from_millis(500)).await;
    if has_video {
        music.play(true);
    }
    sleep(Duration::from_secs(1)).await;

    room.crash();
    let launch = launcher(script.clone());
    let silence = Music::new(false);
    let (mut world, _) = world
        .crash_with_help(launch, room.launcher(), silence.helpers())
        .await;
    room.answer_wholes(vec![Whole::Text(ORDER); 2]);
    let (utt, send) = (UttId(1), true);
    world.tell(Event::KeptChosen { utt, send }).await;
    let (_, rest) = wait_for_rest(&mut world).await;
    let sent = script.lock().unwrap().prompts.len();
    (rest, sent)
}

#[tokio::test(start_paused = true)]
async fn a_sentence_that_was_cut_off_goes_out_if_this_pc_was_silent() {
    assert_eq!(send_after_cut(false).await, (Rest::Done, 1));
    let why = KeptWhy::Transcribe(Problem::Recognition);
    assert_eq!(send_after_cut(true).await, (Rest::Kept(why), 0));
}
