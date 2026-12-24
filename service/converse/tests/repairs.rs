//! Spoken orders with mistakes of the recogniser, which somebody repairs before the assistant gets
//! them.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::neopi::{Act, Reply, Shared, launcher};
use common::room::{Room, Whole};
use common::{World, begin_repairing, find_cues};
use gruve_converse::{Repairer, repair_with};
use gruve_events::{Command, Cue, EarState, Event, Problem, Rest};
use gruve_openrouter::Key;
use gruve_openrouter::stand_in::{self, StandIn};
use gruve_spoken_order::{Service, Shaper};
use serde_json::json;
use tokio::time::sleep;

const HEARD: &str = "Paws the video.";
const REPAIRED: &str = "Pause the video.";

async fn begin(repairer: Repairer) -> (World, Room, Shared) {
    let script = Shared::default();
    script.lock().unwrap().replies = [Reply::Turn(vec![Act::Report("yes", "Paused.")])].into();
    let room = Room::default();
    room.answer_wholes([Whole::Text(HEARD)]);
    let launcher = launcher(script.clone());
    let mut world = begin_repairing(launcher, room.launcher(), Some(repairer)).await;
    let is_asleep = |event: &Event| {
        let state = EarState::Asleep;
        matches!(event, Event::Ear { state: it, .. } if *it == state)
    };
    world.wait_for(is_asleep).await;
    (world, room, script)
}

impl World {
    async fn give_order(&self, room: &Room) {
        self.press().await;
        room.say(HEARD).await;
        self.press().await;
    }

    /// The key goes down, and the sound that answers it is over.
    async fn press(&self) {
        self.tell(Event::KeyTalk { down: true }).await;
        sleep(Duration::from_secs(1)).await;
    }

    /// Returns the sounds until the order has ended, and how it ended.
    async fn finish(&mut self) -> (Vec<&'static str>, Rest) {
        let is_rest = |event: &Event| matches!(event, Event::UttRest { .. });
        let events = self.wait_for(is_rest).await;
        match events.last().unwrap().event {
            Event::UttRest { rest, .. } => (find_cues(&events), rest),
            _ => unreachable!(),
        }
    }
}

fn find_order(script: &Shared) -> String {
    let prompts = &script.lock().unwrap().prompts;
    assert_eq!(prompts.len(), 1);
    prompts[0].clone()
}

/// Repairs after that time.
fn repair_after(wait: Duration) -> Repairer {
    Box::new(move |utt, raw| {
        assert_eq!(raw, HEARD);
        Box::pin(async move {
            sleep(wait).await;
            let text = REPAIRED.to_owned();
            Event::Shaped { utt, text }
        })
    })
}

#[tokio::test(start_paused = true)]
async fn the_assistant_gets_the_repaired_order_and_what_was_heard() {
    let (mut world, room, script) = begin(repair_after(Duration::from_secs(1))).await;
    world.give_order(&room).await;

    let (cues, rest) = world.finish().await;
    assert_eq!(rest, Rest::Done);
    assert!(!cues.contains(&Cue::Raw.name()), "{cues:?}");
    let order = find_order(&script);
    assert!(order.contains(REPAIRED), "{order}");
    assert!(order.contains(&format!("As heard: {HEARD}")), "{order}");
}

#[tokio::test(start_paused = true)]
async fn an_order_that_cannot_be_repaired_goes_out_as_it_was_heard() {
    let fail: Repairer = Box::new(|utt, _| {
        let problem = Problem::Network;
        Box::pin(async move { Event::ShapeFailed { utt, problem } })
    });
    for repairer in [fail, repair_after(Duration::from_secs(60))] {
        let (mut world, room, script) = begin(repairer).await;
        world.give_order(&room).await;

        let (cues, rest) = world.finish().await;
        assert_eq!(rest, Rest::Done);
        assert!(cues.contains(&Cue::Raw.name()), "{cues:?}");
        assert!(!find_order(&script).contains(REPAIRED));
    }
}

/// Counts when it is dropped.
struct Request(Arc<Mutex<usize>>);

impl Drop for Request {
    fn drop(&mut self) {
        *self.0.lock().unwrap() += 1;
    }
}

#[tokio::test(start_paused = true)]
async fn a_repair_that_nobody_waits_for_is_given_up() {
    let given_up = Arc::new(Mutex::new(0));
    let count = Arc::clone(&given_up);
    let hang: Repairer = Box::new(move |_, _| {
        let request = Request(Arc::clone(&count));
        Box::pin(async move {
            let _request = request;
            std::future::pending().await
        })
    });
    let (mut world, room, script) = begin(hang).await;
    world.give_order(&room).await;
    let command = Command::Stop;
    world.tell(Event::User { command }).await;

    let (_, rest) = world.finish().await;
    assert_eq!(rest, Rest::Dropped);
    world.settle().await;
    assert_eq!(*given_up.lock().unwrap(), 1);
    assert!(script.lock().unwrap().prompts.is_empty());
}

/// The clock runs here, because the words really leave through a socket.
#[tokio::test]
async fn the_real_repair_passes_on_what_the_model_wrote() {
    let reply = json!({"choices": [
        {"finish_reason": "stop", "message": {"role": "assistant", "content": REPAIRED}},
    ]});
    let (stand_in, url) = StandIn::start([stand_in::Reply::Json(reply)]).await;
    let key = Key::new("invented-key".to_owned());
    let service = Service {
        url,
        ..Service::new("some/model".to_owned(), key)
    };
    let (mut world, room, script) = begin(repair_with(Shaper::new(service).unwrap())).await;
    world.give_order(&room).await;

    assert_eq!(world.finish().await.1, Rest::Done);
    assert!(find_order(&script).contains(REPAIRED));
    let requests = stand_in.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["messages"][1]["content"], HEARD);
}
