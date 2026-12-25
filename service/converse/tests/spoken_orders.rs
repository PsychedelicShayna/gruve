//! Orders that are spoken after pressing the talk key, against a listener and a NeoPi that follow
//! a script. Both speak the real protocols.

mod common;

use std::time::Duration;

use common::neopi::{Act, Reply, Shared, launcher};
use common::room::{Room, Whole};
use common::{World, begin_listening, find_cues};
use gruve_events::{Command, Cue, EarState, Envelope, Event, KeptWhy, Problem, Rest, UttId};
use tokio::time::sleep;

const ORDER: &str = "Is the library open on Sundays?";

async fn begin(replies: Vec<Reply>) -> (World, Room, Shared) {
    let script = Shared::default();
    script.lock().unwrap().replies = replies.into();
    let room = Room::default();
    let mut world = begin_listening(launcher(script.clone()), room.launcher()).await;
    world
        .wait_for(|event| is_ear(event, EarState::Asleep))
        .await;
    (world, room, script)
}

fn answer_yes() -> Vec<Reply> {
    vec![Reply::Turn(vec![Act::Report("yes", "Until six.")])]
}

fn is_ear(event: &Event, wanted: EarState) -> bool {
    matches!(event, Event::Ear { state, .. } if *state == wanted)
}

fn is_rest(event: &Event) -> bool {
    matches!(event, Event::UttRest { .. })
}

fn find_rest(events: &[Envelope]) -> Option<Rest> {
    events
        .iter()
        .rev()
        .find_map(|envelope| match envelope.event {
            Event::UttRest { rest, .. } => Some(rest),
            _ => None,
        })
}

/// The microphone hands over a tenth of a second at a time.
#[track_caller]
fn assert_loud_for(samples: &[i16], ms: usize) {
    let loud = samples.iter().filter(|sample| **sample != 0).count() / 16;
    assert!(loud.abs_diff(ms) <= 100, "{loud} ms");
}

impl World {
    /// The key goes down and up, and the sound that answers it is over.
    async fn press(&self) {
        self.tell(Event::KeyTalk { down: true }).await;
        sleep(Duration::from_secs(1)).await;
    }

    /// The recording of the newest order on disk.
    fn read_recording(&self) -> Vec<i16> {
        let orders = self.folder.path().join("state/orders");
        let folders = std::fs::read_dir(orders).unwrap();
        let newest = folders.map(|it| it.unwrap().path()).max().unwrap();
        let file = std::fs::read(newest.join("audio.wav")).unwrap();
        let samples = file[44..].as_chunks().0.iter();
        samples.map(|pair| i16::from_le_bytes(*pair)).collect()
    }
}

#[tokio::test(start_paused = true)]
async fn a_spoken_order_reaches_the_assistant() {
    let (mut world, room, script) = begin(answer_yes()).await;
    room.answer_wholes([Whole::Text(ORDER)]);
    // Nothing is heard before the key.
    assert_eq!(room.count_openings(), 0);

    world.press().await;
    assert!(room.is_open());
    room.say("Is the library open on Sunday?").await;
    world.press().await;

    let events = world.wait_for(is_rest).await;
    assert_eq!(find_rest(&events), Some(Rest::Done));
    let prompts = script.lock().unwrap().prompts.clone();
    assert_eq!(prompts.len(), 1);
    assert!(prompts[0].contains(ORDER), "{}", prompts[0]);

    let mut events = events;
    events.extend(world.settle().await);
    let cues = find_cues(&events);
    for cue in [Cue::Listening, Cue::Transcribed, Cue::Sent] {
        assert!(cues.contains(&cue.name()), "{cues:?}");
    }
    assert!(!room.is_open());

    // The recogniser and the disk have all that was said.
    let is_loud = |samples: &[i16]| samples.iter().filter(|it| **it > 0).count();
    let asked = room.list_asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(is_loud(&asked[0]), is_loud(&world.read_recording()));
    assert!(is_loud(&asked[0]) >= 32_000);
}

#[tokio::test(start_paused = true)]
async fn a_sound_of_gruve_is_not_speech() {
    let (mut world, room, _) = begin(Vec::new()).await;
    world.tell(Event::KeyTalk { down: true }).await;
    // The first sound opens the microphone and is heard in it.
    sleep(Duration::from_millis(20)).await;
    room.sound(Some("Okay."), Duration::from_millis(150)).await;

    let events = world.wait_for(is_rest).await;
    assert_eq!(find_rest(&events), Some(Rest::Empty));
    let is_speech = |event: &Event| {
        matches!(
            event,
            Event::SpeechStart { .. } | Event::SpeechEnd { .. } | Event::TextSegment { .. }
        )
    };
    assert!(!events.iter().any(|envelope| is_speech(&envelope.event)));
    assert!(room.list_asked().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_sound_of_gruve_is_not_speech_when_the_key_is_pressed_right_behind_it() {
    let (mut world, room, _) = begin(Vec::new()).await;
    world.tell(Event::KeyTalk { down: true }).await;
    sleep(Duration::from_millis(20)).await;
    let press = async {
        // The listener has not told the end of the sound yet.
        sleep(Duration::from_millis(500)).await;
        world.tell(Event::KeyTalk { down: true }).await;
    };
    tokio::join!(room.sound(Some("Okay."), Duration::from_millis(150)), press);

    let events = world.wait_for(is_rest).await;
    assert_eq!(find_rest(&events), Some(Rest::Empty));
    let is_speech = |event: &Event| matches!(event, Event::SpeechStart { .. });
    assert!(!events.iter().any(|envelope| is_speech(&envelope.event)));
}

#[tokio::test(start_paused = true)]
async fn whoever_dictates_right_behind_an_order_does_not_add_to_it() {
    let (mut world, room, script) = begin(answer_yes()).await;
    room.answer_wholes([Whole::Text(ORDER), Whole::Text(ORDER)]);
    world.press().await;
    // The listener hears no pause between the two.
    let dictate = async {
        sleep(Duration::from_secs(1)).await;
        world.tell(Event::Dictation { active: true }).await;
    };
    let both = "Is the library open on Sundays? Dear diary, nobody reads this.";
    tokio::join!(room.sound(Some(both), Duration::from_secs(4)), dictate);
    world.tell(Event::Dictation { active: false }).await;

    let mut events = world.wait_for(is_rest).await;
    assert_eq!(find_rest(&events), Some(Rest::Done));
    events.extend(world.settle().await);
    let prompts = script.lock().unwrap().prompts.clone();
    assert_eq!(prompts.len(), 1);
    assert!(prompts[0].contains(ORDER), "{}", prompts[0]);
    let is_told = |it: &Envelope| format!("{:?}", it.event).contains("diary");
    assert!(!events.iter().any(is_told));
    for samples in room.list_asked() {
        assert_loud_for(&samples, 1_050);
    }
    assert_loud_for(&world.read_recording(), 1_050);
}

#[tokio::test(start_paused = true)]
async fn an_order_right_behind_a_dictation_has_no_dictated_words() {
    // They may let go of the dictation key before their last word is over.
    for pause in [0, 600].map(Duration::from_millis) {
        let replies = [answer_yes(), answer_yes()].concat();
        let (mut world, room, script) = begin(replies).await;
        room.answer_wholes([ORDER, "Dim the light.", "Dim the light."].map(Whole::Text));
        world.press().await;
        room.say(ORDER).await;
        world.tell(Event::Dictation { active: true }).await;
        sleep(Duration::from_millis(300)).await;
        // The microphone is still open for a moment, and the listener hears no pause.
        let press = async {
            sleep(Duration::from_secs(1)).await;
            world.tell(Event::Dictation { active: false }).await;
            sleep(pause).await;
            world.tell(Event::KeyTalk { down: true }).await;
            sleep(Duration::from_secs(5)).await;
            world.tell(Event::KeyTalk { down: true }).await;
        };
        let both = "Dear diary, nobody reads this. Dim the light.";
        tokio::join!(room.sound(Some(both), Duration::from_secs(3)), press);

        let events = world.settle().await;
        let is_told = |it: &Envelope| format!("{:?}", it.event).contains("diary");
        assert!(!events.iter().any(is_told));
        let prompts = script.lock().unwrap().prompts.clone();
        assert!(prompts[0].contains(ORDER), "{}", prompts[0]);
        assert!(prompts[1].contains("Dim the light."), "{prompts:?}");
        // Whatever they said before the key is in nothing that is recognised or kept.
        let after_key = 2_000 - (pause.as_millis() as usize).max(100);
        let asked = room.list_asked();
        assert_eq!(asked.len(), 3);
        for samples in &asked[1..] {
            assert_loud_for(samples, after_key);
        }
        assert_loud_for(&world.read_recording(), after_key);
    }
}

#[tokio::test(start_paused = true)]
async fn the_last_dictated_word_does_not_add_to_the_order_before() {
    let (mut world, room, script) = begin(answer_yes()).await;
    room.answer_wholes([Whole::Text(ORDER)]);
    world.press().await;
    room.say(ORDER).await;
    world.tell(Event::Dictation { active: true }).await;
    sleep(Duration::from_millis(300)).await;
    // They let go of the dictation key before the word is over.
    let release = async {
        sleep(Duration::from_secs(1)).await;
        world.tell(Event::Dictation { active: false }).await;
    };
    let dictated = Some("Dear diary, nobody reads this");
    tokio::join!(room.sound(dictated, Duration::from_secs(2)), release);

    let events = world.settle().await;
    let is_speech = |it: &&Envelope| matches!(it.event, Event::SpeechStart { .. });
    assert_eq!(events.iter().filter(is_speech).count(), 1);
    assert_eq!(script.lock().unwrap().prompts.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn whoever_speaks_during_a_sound_is_heard() {
    let (mut world, room, script) = begin(answer_yes()).await;
    room.answer_wholes([Whole::Text(ORDER)]);
    world.tell(Event::KeyTalk { down: true }).await;
    sleep(Duration::from_millis(20)).await;
    room.say(ORDER).await;
    world.press().await;

    let events = world.wait_for(is_rest).await;
    assert_eq!(find_rest(&events), Some(Rest::Done));
    assert!(script.lock().unwrap().prompts[0].contains(ORDER));
}

#[tokio::test(start_paused = true)]
async fn a_short_word_behind_a_pause_is_a_part_of_the_order() {
    let whole = "Delete the old logs. Not today.";
    let (mut world, room, script) = begin(answer_yes()).await;
    room.answer_wholes(["Delete the old logs.", whole].map(Whole::Text));
    world.press().await;
    room.say("Delete the old logs.").await;
    // The listener has told by now that they paused, and the recogniser that it has the words.
    let word = Duration::from_millis(500);
    room.sound(Some("Not today."), word).await;
    world.press().await;

    let events = world.wait_for(is_rest).await;
    assert_eq!(find_rest(&events), Some(Rest::Done));
    assert!(script.lock().unwrap().prompts[0].contains(whole));
    assert_loud_for(room.list_asked().last().unwrap(), 2_500);
}

#[tokio::test(start_paused = true)]
async fn only_the_newest_recording_is_recognised() {
    let (mut world, room, script) = begin(answer_yes()).await;
    room.answer_wholes([
        Whole::Hangs,
        Whole::Text("Look at the library. Is it open?"),
    ]);
    world.press().await;
    room.say("Look at the library.").await;
    room.say("Is it open?").await;
    world.press().await;

    let events = world.wait_for(is_rest).await;
    assert_eq!(find_rest(&events), Some(Rest::Done));
    assert_eq!(room.count_given_up(), 1);
    // The conversation learned that the first answer will not come.
    let is_given_up = |envelope: &&Envelope| {
        matches!(envelope.event, Event::TextWholeFailed { utt: UttId(1), .. })
    };
    assert_eq!(events.iter().filter(is_given_up).count(), 1);
    let asked = room.list_asked();
    assert!(asked[1].len() > asked[0].len());
    assert_eq!(script.lock().unwrap().prompts.len(), 1);
}

/// The listener is sure of speech only after a moment, and the key can come before that.
#[tokio::test(start_paused = true)]
async fn whoever_still_speaks_when_the_key_is_pressed_is_heard_to_the_end() {
    let (mut world, room, script) = begin(answer_yes()).await;
    room.answer_wholes([Whole::Text("Is the library open?"), Whole::Text(ORDER)]);
    room.notice_speech_after(Duration::from_millis(150));

    world.press().await;
    room.say("Is the library open?").await;
    let press = async {
        sleep(Duration::from_millis(50)).await;
        world.press().await;
    };
    tokio::join!(room.say("On Sunday?"), press);

    let events = world.wait_for(is_rest).await;
    assert_eq!(find_rest(&events), Some(Rest::Done));
    let prompts = script.lock().unwrap().prompts.clone();
    assert_eq!(prompts.len(), 1);
    assert!(prompts[0].contains(ORDER), "{}", prompts[0]);
}

/// The microphone stays open for a moment behind an order. The listener tells only after a while that
/// somebody has finished, and the key can come before that.
#[tokio::test(start_paused = true)]
async fn words_that_were_over_before_the_key_are_not_recognised_again() {
    let (mut world, room, script) = begin(answer_yes()).await;
    room.answer_wholes([Whole::Text(ORDER)]);
    world.press().await;
    world.tell(Event::KeyTalk { down: true }).await;
    let command = Command::NeverMind;
    world.tell(Event::User { command }).await;
    world.wait_for(is_rest).await;

    let press = async {
        sleep(Duration::from_millis(1_300)).await;
        world.press().await;
    };
    tokio::join!(room.sound(Some("See you!"), Duration::from_secs(1)), press);
    room.sound(Some(ORDER), Duration::from_secs(3)).await;
    world.press().await;

    let events = world.wait_for(is_rest).await;
    assert_eq!(find_rest(&events), Some(Rest::Done));
    let prompts = script.lock().unwrap().prompts.clone();
    assert!(prompts[0].contains(ORDER) && !prompts[0].contains("See you"));
    for samples in room.list_asked() {
        assert_loud_for(&samples, 3_000);
    }
}

/// The listener is sure of speech only after a moment, and the key can come before that. By then the
/// recording has begun without the first sound of the sentence.
#[tokio::test(start_paused = true)]
async fn a_sentence_that_began_before_the_key_is_recorded_from_its_first_sound() {
    let (mut world, room, script) = begin(answer_yes()).await;
    room.answer_wholes([Whole::Text(ORDER)]);
    room.notice_speech_after(Duration::from_millis(600));
    world.press().await;
    world.tell(Event::KeyTalk { down: true }).await;
    let command = Command::NeverMind;
    world.tell(Event::User { command }).await;
    world.wait_for(is_rest).await;

    let press = async {
        sleep(Duration::from_millis(500)).await;
        world.tell(Event::KeyTalk { down: true }).await;
    };
    tokio::join!(room.sound(Some(ORDER), Duration::from_secs(3)), press);
    world.press().await;

    let events = world.wait_for(is_rest).await;
    assert_eq!(find_rest(&events), Some(Rest::Done));
    assert!(script.lock().unwrap().prompts[0].contains(ORDER));
    assert_eq!(room.list_asked().len(), 1);
    assert_loud_for(&room.list_asked()[0], 3_000);
    assert_loud_for(&world.read_recording(), 3_000);
}

/// Whoever is still speaking when the key is pressed twice says the end of the first order.
#[tokio::test(start_paused = true)]
async fn an_order_is_recorded_to_its_end_although_the_next_one_has_begun() {
    let answers = [answer_yes(), answer_yes()].concat();
    let (mut world, room, script) = begin(answers).await;
    room.answer_wholes([Whole::Text(ORDER), Whole::Text("Feed the cat.")]);
    world.press().await;
    let press_twice = async {
        sleep(Duration::from_millis(1_000)).await;
        world.tell(Event::KeyTalk { down: true }).await;
        sleep(Duration::from_millis(200)).await;
        world.tell(Event::KeyTalk { down: true }).await;
    };
    tokio::join!(room.sound(Some(ORDER), Duration::from_secs(3)), press_twice);
    room.sound(Some("Feed the cat."), Duration::from_secs(2))
        .await;
    world.press().await;

    world.wait_for(is_rest).await;
    world.wait_for(is_rest).await;
    let asked = room.list_asked();
    assert_eq!(asked.len(), 2);
    assert_loud_for(&asked[0], 3_000);
    assert_loud_for(&asked[1], 2_000);
    let prompts = script.lock().unwrap().prompts.clone();
    assert!(prompts[0].contains(ORDER) && prompts[1].contains("Feed the cat."));
}

/// Somebody says one more word and presses the key, and the microphone is gone before the listener
/// tells of that.
async fn lose_the_last_word(world: &World, room: &Room) {
    room.notice_speech_after(Duration::from_secs(3));
    let press = async {
        sleep(Duration::from_millis(400)).await;
        world.tell(Event::KeyTalk { down: true }).await;
        let why = Problem::NoMicrophone;
        room.publish(Event::MicDown { why }).await;
    };
    // Without a microphone, it never does.
    tokio::select! {
        () = room.sound(None, Duration::from_millis(500)) => {}
        () = press => {}
    }
}

#[tokio::test(start_paused = true)]
async fn an_order_does_not_go_out_without_a_word_that_nobody_told_of() {
    let (mut world, room, script) = begin(answer_yes()).await;
    room.answer_wholes([Whole::Text("Is the library open?"), Whole::Text(ORDER)]);
    world.press().await;
    room.say("Is the library open?").await;
    lose_the_last_word(&world, &room).await;

    // Nobody knows yet whether this PC said the words that only the whole recording has.
    let events = world.wait_for(is_rest).await;
    let why = KeptWhy::Transcribe(Problem::Recognition);
    assert_eq!(find_rest(&events), Some(Rest::Kept(why)));
    assert!(script.lock().unwrap().prompts.is_empty());
    let asked = room.list_asked();
    assert_loud_for(asked.last().unwrap(), 2_400);
}

#[tokio::test(start_paused = true)]
async fn such_a_word_is_recorded_too_if_the_order_seemed_to_be_over_before() {
    let (mut world, room, script) = begin(answer_yes()).await;
    let first = "Look something up. Thank you.";
    let second = "Look something up. Thank you. Is the library open?";
    // As long as the first answer is missing, the order can still go on.
    room.answer_wholes([Whole::Hangs, Whole::Text(second), Whole::Text(second)]);
    world.press().await;
    room.say(first).await;
    let is_ended = |event: &Event| matches!(event, Event::UttEnded { .. });
    world.wait_for(is_ended).await;
    let is_reopened = |event: &Event| matches!(event, Event::UttReopened { .. });
    room.say("Is the library open?").await;
    world.wait_for(is_reopened).await;
    lose_the_last_word(&world, &room).await;

    world.wait_for(is_rest).await;
    assert!(script.lock().unwrap().prompts[0].contains(second));
    let asked = room.list_asked();
    assert_loud_for(asked.last().unwrap(), 4_400);
}

#[tokio::test(start_paused = true)]
async fn an_order_that_nobody_understands_is_kept_with_its_recording() {
    let (mut world, room, script) = begin(answer_yes()).await;
    room.answer_wholes(vec![Whole::Fails; 3]);
    world.press().await;
    room.sound(None, Duration::from_secs(2)).await;
    world.press().await;

    let events = world.wait_for(is_rest).await;
    let why = KeptWhy::Transcribe(Problem::Recognition);
    assert_eq!(find_rest(&events), Some(Rest::Kept(why)));
    assert!(script.lock().unwrap().prompts.is_empty());
    assert!(world.read_recording().len() >= 32_000);
    let before = room.list_asked().len();

    // Later the recogniser works again.
    world.settle().await;
    room.answer_wholes([Whole::Text(ORDER), Whole::Text(ORDER)]);
    let utt = UttId(1);
    world.tell(Event::KeptChosen { utt, send: true }).await;
    let events = world.wait_for(is_rest).await;
    assert_eq!(find_rest(&events), Some(Rest::Done));
    assert!(room.list_asked().len() > before);
    assert!(script.lock().unwrap().prompts[0].contains(ORDER));
}

#[tokio::test(start_paused = true)]
async fn an_order_survives_the_end_of_the_listener() {
    let (mut world, room, script) = begin(answer_yes()).await;
    room.answer_wholes([Whole::Text("Is the library")]);
    world.press().await;
    room.say("Is the library").await;
    room.crash();

    let events = world.wait_for(is_rest).await;
    assert_eq!(find_rest(&events), Some(Rest::Kept(KeptWhy::MicLost)));
    let is_told = |envelope: &Envelope| matches!(&envelope.event, Event::Notice { text, .. } if text.contains("it crashed"));
    let mut events = events;
    events.extend(
        world
            .wait_for(|event| is_ear(event, EarState::Asleep))
            .await,
    );
    assert!(events.iter().any(is_told));
    assert_eq!(room.count_programs(), 2);

    room.answer_wholes([Whole::Text("Is the library"), Whole::Text("Is the library")]);
    let utt = UttId(1);
    world.tell(Event::KeptChosen { utt, send: true }).await;
    let events = world.wait_for(is_rest).await;
    assert_eq!(find_rest(&events), Some(Rest::Done));
    assert!(script.lock().unwrap().prompts[0].contains("Is the library"));

    // The new program counts from the beginning, and the conversation does not notice.
    world.settle().await;
    room.answer_wholes([Whole::Text(ORDER)]);
    script.lock().unwrap().replies.extend(answer_yes());
    world.press().await;
    room.say(ORDER).await;
    world.press().await;
    let events = world.wait_for(is_rest).await;
    assert_eq!(find_rest(&events), Some(Rest::Done));
    let samples: Vec<u64> = events.iter().map(|envelope| envelope.audio).collect();
    assert!(samples.is_sorted());
}

#[tokio::test(start_paused = true)]
async fn a_microphone_that_is_missing_is_told_each_time() {
    let (mut world, room, script) = begin(answer_yes()).await;
    room.remove_microphone(true);
    for _ in 0..2 {
        world.press().await;
        let events = world.settle().await;
        assert!(find_cues(&events).contains(&Cue::ErrorEngine.name()));
    }

    room.remove_microphone(false);
    room.answer_wholes([Whole::Text(ORDER)]);
    world.press().await;
    room.say(ORDER).await;
    world.press().await;
    let events = world.wait_for(is_rest).await;
    assert_eq!(find_rest(&events), Some(Rest::Done));
    assert_eq!(script.lock().unwrap().prompts.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn without_a_listener_typing_still_works() {
    let script = Shared::default();
    script.lock().unwrap().replies = answer_yes().into();
    let room = Room::default();
    room.remove_program(true);
    let mut world = begin_listening(launcher(script.clone()), room.launcher()).await;
    let is_told = |event: &Event| matches!(event, Event::Notice { .. });
    world.wait_for(is_told).await;

    world.press().await;
    world.type_in(ORDER).await;
    let events = world.wait_for(is_rest).await;
    assert_eq!(find_rest(&events), Some(Rest::Done));
    assert!(find_cues(&events).contains(&Cue::ErrorEngine.name()));

    // It is looked for again, and nothing more is said about it.
    sleep(Duration::from_secs(120)).await;
    let events = world.settle().await;
    assert!(!events.iter().any(|envelope| is_told(&envelope.event)));
    room.remove_program(false);
    world
        .wait_for(|event| is_ear(event, EarState::Asleep))
        .await;
}

#[tokio::test(start_paused = true)]
async fn a_listener_that_ends_in_the_middle_of_a_sentence_loses_nothing() {
    let (mut world, room, script) = begin(answer_yes()).await;
    world.press().await;
    let speaker = room.clone();
    tokio::spawn(async move { speaker.say(ORDER).await });
    sleep(Duration::from_millis(1_500)).await;
    room.crash();

    let events = world.wait_for(is_rest).await;
    assert_eq!(find_rest(&events), Some(Rest::Kept(KeptWhy::MicLost)));
    assert!(world.read_recording().len() >= 16_000);

    world.settle().await;
    room.answer_wholes(vec![Whole::Text("Is the library"); 2]);
    let utt = UttId(1);
    world.tell(Event::KeptChosen { utt, send: true }).await;
    let events = world.wait_for(is_rest).await;
    assert_eq!(find_rest(&events), Some(Rest::Done));
    assert!(script.lock().unwrap().prompts[0].contains("Is the library"));
}
