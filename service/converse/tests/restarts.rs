//! The service dies in the middle of something and is started again. The journal in the same folder is
//! all that the new one has.

mod common;

use std::time::Duration;

use common::neopi::{Act, Reply, Shared, launcher};
use common::room::{Room, Whole};
use common::{World, begin_listening};
use gruve_events::{Command, Cue, Envelope, Event, KeptWhy, Problem, Rest, Snapshot, Timer, UttId};
use tokio::time::sleep;

const ORDER: &str = "Is the library open on Sundays?";

async fn begin(replies: Vec<Reply>) -> (World, Room, Shared) {
    let script = Shared::default();
    script.lock().unwrap().replies = replies.into();
    let room = Room::default();
    let mut world = begin_listening(launcher(script.clone()), room.launcher()).await;
    world
        .wait_for(|event| matches!(event, Event::Ear { .. }))
        .await;
    (world, room, script)
}

fn answer_yes() -> Reply {
    Reply::Turn(vec![Act::Report("yes", "Until six.")])
}

fn is_rest(event: &Event) -> bool {
    matches!(event, Event::UttRest { .. })
}

fn find_rest(events: &[Envelope]) -> Option<(UttId, Rest)> {
    let mut events = events.iter().rev();
    events.find_map(|envelope| match envelope.event {
        Event::UttRest { utt, rest } => Some((utt, rest)),
        _ => None,
    })
}

fn list_kept(snapshot: &Snapshot) -> Vec<(UttId, KeptWhy)> {
    let kept = snapshot.kept.iter();
    kept.map(|order| (order.utt, order.why)).collect()
}

impl World {
    /// Everything that belongs to the service dies with it.
    async fn restart(self, room: &Room, script: &Shared) -> (World, Snapshot) {
        room.crash();
        self.crash(launcher(script.clone()), room.launcher()).await
    }

    async fn press(&self) {
        self.tell(Event::KeyTalk { down: true }).await;
        sleep(Duration::from_secs(1)).await;
    }

    async fn send_again(&mut self, utt: UttId) -> Option<(UttId, Rest)> {
        self.tell(Event::KeptChosen { utt, send: true }).await;
        find_rest(&self.wait_for(is_rest).await)
    }
}

#[tokio::test(start_paused = true)]
async fn an_order_survives_a_restart_in_the_middle_of_a_sentence() {
    let (world, room, script) = begin(vec![answer_yes(), answer_yes()]).await;
    world.press().await;
    let speaker = room.clone();
    tokio::spawn(async move { speaker.say(ORDER).await });
    sleep(Duration::from_millis(1_500)).await;

    let (mut world, snapshot) = world.restart(&room, &script).await;
    let utt = UttId(1);
    assert_eq!(list_kept(&snapshot), [(utt, KeptWhy::Restarted)]);
    assert!(script.lock().unwrap().prompts.is_empty());

    // Its recording is still there, up to the last half second.
    room.answer_wholes(vec![Whole::Text("Is the library"); 2]);
    assert_eq!(world.send_again(utt).await, Some((utt, Rest::Done)));
    assert!(script.lock().unwrap().prompts[0].contains("Is the library"));
    let is_loud = |samples: &[i16]| samples.iter().filter(|it| **it > 0).count();
    assert!(is_loud(&room.list_asked()[0]) >= 8_000);

    // Whatever is new has its own number and place.
    world.settle().await;
    room.answer_wholes([Whole::Text(ORDER)]);
    world.press().await;
    room.say(ORDER).await;
    world.press().await;
    let events = world.wait_for(is_rest).await;
    assert_eq!(find_rest(&events), Some((UttId(2), Rest::Done)));
    assert!(events.iter().map(|it| it.audio).is_sorted());
    assert!(script.lock().unwrap().prompts[1].contains(ORDER));
}

/// The listener told only behind the key that the sentence had begun before it, and the key was
/// pressed twice before the sentence was over.
#[tokio::test(start_paused = true)]
async fn the_recogniser_gets_the_same_sound_after_a_restart() {
    let (mut world, room, script) = begin(vec![answer_yes()]).await;
    room.notice_speech_after(Duration::from_millis(600));
    world.press().await;
    world.tell(Event::KeyTalk { down: true }).await;
    let command = Command::NeverMind;
    world.tell(Event::User { command }).await;
    world.wait_for(is_rest).await;

    room.answer_wholes(vec![Whole::Fails; 3]);
    let press = async {
        for pause_ms in [500, 1_000, 200] {
            sleep(Duration::from_millis(pause_ms)).await;
            world.tell(Event::KeyTalk { down: true }).await;
        }
    };
    tokio::join!(room.sound(None, Duration::from_secs(3)), press);
    let events = world.wait_for(is_rest).await;
    let why = KeptWhy::Transcribe(Problem::Recognition);
    let utt = UttId(2);
    assert_eq!(find_rest(&events), Some((utt, Rest::Kept(why))));
    let before = room.list_asked();

    let (mut world, snapshot) = world.restart(&room, &script).await;
    assert!(list_kept(&snapshot).contains(&(utt, why)));
    room.answer_wholes(vec![Whole::Text(ORDER); 2]);
    assert_eq!(world.send_again(utt).await, Some((utt, Rest::Done)));
    let after = room.list_asked();
    assert!(after.len() > before.len());
    assert!(after[before.len()..].iter().any(|it| *it == before[0]));
    let loud = before[0].iter().filter(|it| **it > 0).count();
    assert!(loud.abs_diff(3 * 16_000) <= 1_600, "{loud} samples");
}

/// The next sentence had begun before the key was pressed for it. So it is also in the sound of the
/// order before, but it is no part of that one.
#[tokio::test(start_paused = true)]
async fn an_order_from_before_a_restart_has_no_words_of_the_next_one() {
    let (mut world, room, script) = begin(vec![answer_yes()]).await;
    let utt = UttId(1);
    let why = KeptWhy::Transcribe(Problem::Recognition);
    room.answer_wholes(vec![Whole::Fails; 3]);
    world.press().await;
    room.sound(None, Duration::from_secs(1)).await;
    world.press().await;
    let events = world.wait_for(is_rest).await;
    assert_eq!(find_rest(&events), Some((utt, Rest::Kept(why))));
    let before = room.list_asked();

    let press = async {
        sleep(Duration::from_millis(500)).await;
        world.press().await;
    };
    tokio::join!(room.sound(Some(ORDER), Duration::from_secs(3)), press);
    let (mut world, snapshot) = world.restart(&room, &script).await;
    assert!(list_kept(&snapshot).contains(&(utt, why)));
    let asked = room.list_asked().len();
    room.answer_wholes(vec![Whole::Text(ORDER); 2]);
    assert_eq!(world.send_again(utt).await, Some((utt, Rest::Done)));
    let after = room.list_asked();
    assert!(after.len() > asked);
    let is_loud = |it: &&i16| **it > 0;
    for sound in after[asked..].iter().chain(&before) {
        let loud = sound.iter().filter(is_loud).count();
        assert!(loud.abs_diff(16_000) <= 1_600, "{loud} samples");
    }
}

fn count_loud_ms(samples: &[i16]) -> usize {
    samples.iter().filter(|it| **it > 0).count() / 16
}

/// One sentence is over and the next one goes on when GRUVE dies. Then somebody presses the key again,
/// and GRUVE dies once more.
#[tokio::test(start_paused = true)]
async fn a_new_recording_cuts_nothing_off_an_older_one() {
    let (world, room, script) = begin(vec![answer_yes()]).await;
    world.press().await;
    room.say("Is the library").await;
    let speaker = room.clone();
    tokio::spawn(async move { speaker.say("open on Sundays?").await });
    sleep(Duration::from_millis(1_500)).await;

    let (mut world, _) = world.restart(&room, &script).await;
    world.settle().await;
    let asked = room.list_asked().len();
    room.answer_wholes(vec![Whole::Text("Try again."), Whole::Text(ORDER)]);
    world.press().await;
    room.say("Try again.").await;
    world.press().await;
    let utt = UttId(1);
    let is_theirs =
        |event: &Event| matches!(event, Event::UttRest { utt: rested, .. } if *rested == utt);
    let events = world.wait_for(is_theirs).await;
    // Nobody can tell whether this PC said the words that only the whole has.
    let rest = find_rest(&events);
    assert!(matches!(rest, Some((_, Rest::Kept(_)))), "{rest:?}");
    let found = room.list_asked()[asked..]
        .iter()
        .map(|it| count_loud_ms(it))
        .max();
    assert!(
        found.is_some_and(|it| (2_900..3_600).contains(&it)),
        "{found:?} ms"
    );
}

#[tokio::test(start_paused = true)]
async fn an_unfinished_sentence_is_known_after_two_restarts() {
    let (mut world, room, script) = begin(vec![answer_yes()]).await;
    let utt = UttId(1);
    // The key comes in the middle of the second sentence, and all beginnings are known when GRUVE
    // dies.
    world.press().await;
    room.say("Is the library").await;
    let speaker = room.clone();
    tokio::spawn(async move { speaker.sound(None, Duration::from_secs(9)).await });
    sleep(Duration::from_millis(1_000)).await;
    world.tell(Event::KeyTalk { down: true }).await;
    let is_all_told = |event: &Event| {
        let Event::TimerFired { timer, .. } = event else {
            return false;
        };
        *timer == Timer::Heard(utt)
    };
    world.wait_for(is_all_told).await;
    sleep(Duration::from_millis(600)).await;

    for _ in 0..2 {
        (world, _) = world.restart(&room, &script).await;
        world.settle().await;
        // Something else that is dropped again.
        world.press().await;
        let command = Command::Stop;
        world.tell(Event::User { command }).await;
        world.settle().await;
    }
    let asked = room.list_asked().len();
    room.answer_wholes(vec![Whole::Text(ORDER); 2]);
    // Nobody can tell whether this PC said the words that only the whole has.
    let rest = world.send_again(utt).await;
    assert!(matches!(rest, Some((_, Rest::Kept(_)))), "{rest:?}");
    let found = room.list_asked()[asked..]
        .iter()
        .map(|it| count_loud_ms(it))
        .max();
    assert!(
        found.is_some_and(|it| (2_900..4_000).contains(&it)),
        "{found:?} ms"
    );
}

#[tokio::test(start_paused = true)]
async fn an_order_that_the_assistant_had_is_not_sent_twice_by_itself() {
    let (mut world, room, script) = begin(vec![Reply::Turn(vec![Act::Stall])]).await;
    world.type_in(ORDER).await;
    let is_running = |event: &Event| matches!(event, Event::TurnStarted);
    let events = world.wait_for(is_running).await;
    let last_seq = events.last().unwrap().seq;

    let (mut world, snapshot) = world.restart(&room, &script).await;
    assert_eq!(list_kept(&snapshot), [(UttId(1), KeptWhy::Restarted)]);
    assert!(snapshot.seq > last_seq);
    world.settle().await;
    assert_eq!(script.lock().unwrap().prompts.len(), 1);

    // The person decides, also after one more restart.
    let (mut world, snapshot) = world.restart(&room, &script).await;
    assert_eq!(list_kept(&snapshot), [(UttId(1), KeptWhy::Restarted)]);
    script.lock().unwrap().replies = vec![answer_yes()].into();
    let done = Some((UttId(1), Rest::Done));
    assert_eq!(world.send_again(UttId(1)).await, done);
    assert_eq!(script.lock().unwrap().prompts.len(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_restart_while_nothing_goes_on_says_nothing() {
    let (mut world, room, script) = begin(vec![answer_yes(), answer_yes()]).await;
    world.type_in(ORDER).await;
    world.wait_for(is_rest).await;
    world.settle().await;

    let (mut world, snapshot) = world.restart(&room, &script).await;
    assert_eq!(list_kept(&snapshot), []);
    let events = world.settle().await;
    // Only that the microphone is there, as after every start.
    let is_said = |it: &Envelope| match it.event {
        Event::CuePlayed { cue } => cue != Cue::Closed,
        Event::Notice { .. } => true,
        _ => false,
    };
    assert!(!events.iter().any(is_said), "{events:?}");

    world.type_in(ORDER).await;
    let events = world.wait_for(is_rest).await;
    assert_eq!(find_rest(&events), Some((UttId(2), Rest::Done)));
}
