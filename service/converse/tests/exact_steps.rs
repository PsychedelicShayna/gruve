//! Orders that end in key presses or with the scout, against a desktop and a scout that are only
//! played. The part that presses keys has threads of its own, so the clock is the real one here.

mod common;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::{fs, thread};

use common::neopi::{Act, Reply, Shared, launcher};
use common::room::{Room, Whole};
use common::{World, begin_with_help};
use gruve_converse::{Helpers, Tell, Worker};
use gruve_desk::{Aim, Area, Desk, DeskStop, Picture, X11Desk};
use gruve_events::{Command, EarState, Envelope, Event, Outcome, Rest, Step};
use gruve_steps::OpenDesk;
use gruve_workers::{Job, News};
use tempfile::TempDir;
use tokio::time::sleep;

const ORDER: &str = "Press left three times.";
const PRESSES: &str = r#"[{"do":"key","key":"Left","times":3,"gap_ms":250}]"#;
const PICTURE: &str = r#"[{"do":"picture"}]"#;

struct Played {
    /// The number of the window in front.
    in_front: u32,
    observed: Arc<tokio::sync::Notify>,
    /// What was done, and in which window.
    done: Vec<(u32, Vec<Step>)>,
    /// A series goes on until somebody stops it.
    is_slow: bool,
    was_stopped: bool,
    /// A picture takes this long until it is a file, and nothing stops that.
    encoding: Duration,
    pictures_taken: usize,
    /// Pictures go here.
    folder: TempDir,
}

#[derive(Clone)]
struct Desktop(Arc<Mutex<Played>>);

impl Desk for Desktop {
    fn aim(&self) -> Option<Aim> {
        let desktop = self.0.lock().unwrap();
        desktop.observed.notify_one();
        Some(Aim {
            window: desktop.in_front,
            process: Some(1),
            program: "firefox".to_owned(),
            class: "Firefox".to_owned(),
            title: String::new(),
            area: Area {
                x: 0,
                y: 0,
                width: 800,
                height: 600,
            },
        })
    }

    fn check(&self, _: &[Step]) -> Result<(), DeskStop> {
        Ok(())
    }

    fn run(
        &mut self,
        aim: &Aim,
        steps: &[Step],
        stop: &AtomicBool,
    ) -> Result<Vec<Picture>, DeskStop> {
        let (is_slow, encoding, png) = {
            let mut played = self.0.lock().unwrap();
            played.done.push((aim.window, steps.to_vec()));
            let png = played.folder.path().join("picture-1.png");
            (played.is_slow, played.encoding, png)
        };
        if is_slow {
            while !stop.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(1));
            }
            self.0.lock().unwrap().was_stopped = true;
            return Err(DeskStop::Stopped { done: 1 });
        }
        if !steps.contains(&Step::Picture) {
            return Ok(Vec::new());
        }
        thread::sleep(encoding);
        fs::write(&png, "a picture").unwrap();
        self.0.lock().unwrap().pictures_taken += 1;
        Ok(vec![Picture {
            png,
            jpeg: Vec::new(),
            width: 800,
            height: 600,
            jpeg_shrunk: 1,
            complete: true,
        }])
    }
}

struct Scene {
    world: World,
    script: Shared,
    room: Room,
    desktop: Desktop,
}

/// Answers every job at once, with what it was given.
struct Scout(Tell);

impl Worker for Scout {
    fn give(&self, job: Job) {
        let report = format!("{} With {} pictures.", job.task, job.pictures.len());
        let outcome = Outcome::Finished;
        (self.0)(News::Ended { outcome, report });
    }
}

/// The assistant answers the first order with these steps, and the news about them with a report.
async fn begin_at(
    open: OpenDesk,
    steps: &'static str,
    task: &'static str,
) -> (World, Shared, Room) {
    let script = Shared::default();
    script.lock().unwrap().replies = [
        Reply::Turn(vec![
            Act::Report("received", ""),
            Act::GiveSteps(steps, task),
        ]),
        Reply::Turn(vec![Act::Report("complete", "That is all.")]),
    ]
    .into();
    let room = Room::default();
    let helpers = Helpers {
        desktop: Some(open),
        scouts: Some(Box::new(|tell| Box::new(Scout(tell)))),
        players: None,
    };
    let mut world = begin_with_help(launcher(script.clone()), room.launcher(), helpers).await;
    let is_asleep = |event: &Event| {
        let state = EarState::Asleep;
        matches!(event, Event::Ear { state: it, .. } if *it == state)
    };
    world.wait_for(is_asleep).await;
    (world, script, room)
}

async fn begin(steps: &'static str, task: &'static str) -> Scene {
    let desktop = Desktop(Arc::new(Mutex::new(Played {
        in_front: 1,
        observed: Arc::default(),
        done: Vec::new(),
        is_slow: false,
        was_stopped: false,
        encoding: Duration::ZERO,
        pictures_taken: 0,
        folder: tempfile::tempdir().unwrap(),
    })));
    let to_open = desktop.clone();
    let open = Arc::new(move || Ok(Box::new(to_open.clone()) as Box<dyn Desk>));
    let (world, script, room) = begin_at(open, steps, task).await;
    Scene {
        world,
        script,
        room,
        desktop,
    }
}

/// The key, the order, and the key again.
async fn say_order(world: &World, room: &Room) {
    room.answer_wholes([Whole::Text(ORDER)]);
    world.tell(Event::KeyTalk { down: true }).await;
    sleep(Duration::from_secs(1)).await;
    room.say(ORDER).await;
    world.tell(Event::KeyTalk { down: true }).await;
}

impl Scene {
    /// The order ends when GRUVE tells how it ended.
    async fn finish(&mut self) -> Vec<Envelope> {
        let is_rest = |event: &Event| matches!(event, Event::UttRest { .. });
        self.world.wait_for(is_rest).await
    }

    async fn wait_for_series(&self) {
        while self.count_series() == 0 {
            sleep(Duration::from_millis(5)).await;
        }
    }

    fn count_series(&self) -> usize {
        self.desktop.0.lock().unwrap().done.len()
    }

    fn find_news(&self) -> String {
        let script = self.script.lock().unwrap();
        assert_eq!(script.prompts.len(), 2);
        script.prompts[1].clone()
    }

    fn find_picture(&self) -> PathBuf {
        let played = self.desktop.0.lock().unwrap();
        played.folder.path().join("picture-1.png")
    }
}

fn find_outcomes(events: &[Envelope]) -> Vec<Outcome> {
    let find = |envelope: &Envelope| match &envelope.event {
        Event::WorkerDone { outcome, .. } => Some(*outcome),
        _ => None,
    };
    events.iter().filter_map(find).collect()
}

fn find_rest(events: &[Envelope]) -> Rest {
    match events.last().unwrap().event {
        Event::UttRest { rest, .. } => rest,
        _ => unreachable!(),
    }
}

#[tokio::test]
async fn fullscreen_uses_the_window_at_speech_start_even_after_focus_moves() {
    const REQUEST: &str = "Full-screen this window.";
    let mut scene = begin(PRESSES, "").await;
    scene.script.lock().unwrap().replies = [Reply::Turn(vec![
        Act::Report("received", ""),
        Act::Bash(|order| {
            assert!(order.contains(REQUEST));
            let line = order
                .lines()
                .find(|line| line.starts_with("window then:"))
                .unwrap();
            let id: u32 = line.rsplit_once("X11 id: ").unwrap().1.parse().unwrap();
            format!("i3-msg '[id={id}] fullscreen enable'")
        }),
        Act::Report("complete", "The window is full-screen."),
    ])]
    .into();
    scene.desktop.0.lock().unwrap().in_front = 42731;
    scene.room.answer_wholes([Whole::Text(REQUEST)]);
    scene.world.tell(Event::KeyTalk { down: true }).await;
    scene
        .world
        .wait_for(|event| matches!(event, Event::UttBegan { .. }))
        .await;
    let observed = scene.desktop.0.lock().unwrap().observed.clone();
    tokio::time::timeout(Duration::from_secs(1), observed.notified())
        .await
        .unwrap();
    scene.desktop.0.lock().unwrap().in_front = 99;
    scene.room.say(REQUEST).await;
    scene.world.tell(Event::KeyTalk { down: true }).await;
    let events = scene.finish().await;
    assert_eq!(find_rest(&events), Rest::Done);
    assert_eq!(
        scene.script.lock().unwrap().bash,
        ["i3-msg '[id=42731] fullscreen enable'"]
    );
    assert_eq!(scene.count_series(), 0);
}

#[tokio::test]
async fn a_spoken_order_presses_keys_in_the_window_in_front() {
    let mut scene = begin(PRESSES, "").await;
    say_order(&scene.world, &scene.room).await;
    let events = scene.finish().await;

    let steps: Vec<Step> = serde_json::from_str(PRESSES).unwrap();
    assert_eq!(scene.desktop.0.lock().unwrap().done, [(1, steps)]);
    assert_eq!(find_outcomes(&events), [Outcome::Finished]);
    let news = scene.find_news();
    assert!(news.contains("3 key presses"), "{news}");
    assert_eq!(find_rest(&events), Rest::Done);
}

#[tokio::test]
async fn nothing_is_pressed_in_a_window_that_came_later() {
    let mut scene = begin(PRESSES, "").await;
    scene.world.type_in(ORDER).await;
    sleep(Duration::from_millis(300)).await;
    scene.desktop.0.lock().unwrap().in_front = 2;
    let events = scene.finish().await;

    assert_eq!(scene.count_series(), 0);
    assert_eq!(find_outcomes(&events), [Outcome::Failed]);
    let news = scene.find_news();
    assert!(news.contains("is not in front any more"), "{news}");
}

#[tokio::test]
async fn a_scout_looks_at_the_picture_that_was_taken() {
    let mut scene = begin(PICTURE, "Find that thread.").await;
    say_order(&scene.world, &scene.room).await;
    let events = scene.finish().await;

    assert_eq!(scene.count_series(), 1);
    assert!(!scene.find_picture().exists());
    assert_eq!(find_outcomes(&events), [Outcome::Finished]);
    let news = scene.find_news();
    assert!(
        news.contains("Find that thread. With 1 pictures."),
        "{news}"
    );
    assert!(!news.contains("nobody has seen it"), "{news}");
    assert_eq!(find_rest(&events), Rest::Done);
}

#[tokio::test]
async fn a_picture_that_nobody_can_look_at_does_not_stay() {
    let mut scene = begin(PICTURE, "").await;
    scene.world.type_in("Take a picture.").await;
    scene.finish().await;

    assert_eq!(scene.count_series(), 1);
    assert!(!scene.find_picture().exists());
    let news = scene.find_news();
    assert!(news.contains("nobody has seen it"), "{news}");
}

#[tokio::test]
async fn stop_ends_the_presses() {
    let mut scene = begin(PRESSES, "").await;
    scene.desktop.0.lock().unwrap().is_slow = true;
    scene.world.type_in(ORDER).await;
    scene.wait_for_series().await;
    assert!(scene.world.handle.ask_status().await.unwrap().is_waiting);

    let command = Command::Stop;
    scene.world.tell(Event::User { command }).await;
    let is_end = |event: &Event| matches!(event, Event::WorkerDone { .. });
    scene.world.wait_for(is_end).await;
    assert!(scene.desktop.0.lock().unwrap().was_stopped);
}

#[tokio::test]
async fn the_end_of_the_service_ends_the_presses() {
    let scene = begin(PRESSES, "").await;
    scene.desktop.0.lock().unwrap().is_slow = true;
    scene.world.type_in(ORDER).await;
    scene.wait_for_series().await;

    scene.world.handle.end().await;
    for _ in 0..200 {
        if scene.desktop.0.lock().unwrap().was_stopped {
            return;
        }
        sleep(Duration::from_millis(10)).await;
    }
    panic!("the keys are still being pressed");
}

#[tokio::test]
async fn no_picture_stays_when_the_service_ends() {
    let scene = begin(PICTURE, "Say what you see.").await;
    scene.desktop.0.lock().unwrap().encoding = Duration::from_millis(400);
    scene.world.type_in("Look at this.").await;
    scene.wait_for_series().await;

    scene.world.handle.end().await;
    // The program is gone right after this, so nobody could delete a picture that comes later.
    assert_eq!(scene.desktop.0.lock().unwrap().pictures_taken, 1);
    assert!(!scene.find_picture().exists());
}

/// The display has a name of its own here, so that no test ever presses keys on the desktop in
/// which somebody runs it.
#[tokio::test]
#[ignore = "needs a private display with a window in front"]
async fn a_spoken_order_presses_keys_in_a_real_window() {
    let display = std::env::var("GRUVE_TEST_DISPLAY").expect("a private display, like :97");
    let folder = tempfile::tempdir().unwrap();
    let pictures = folder.path().to_owned();
    let open = Arc::new(move || {
        let desk = X11Desk::open(&display, pictures.clone())?;
        Ok(Box::new(desk) as Box<dyn Desk>)
    });
    let steps = r#"[{"do":"key","key":"Left","times":3,"gap_ms":250},{"do":"picture"}]"#;
    let (mut world, script, room) = begin_at(open, steps, "").await;

    say_order(&world, &room).await;
    let is_rest = |event: &Event| matches!(event, Event::UttRest { .. });
    let events = world.wait_for(is_rest).await;
    let news = script.lock().unwrap().prompts[1].clone();
    assert_eq!(find_outcomes(&events), [Outcome::Finished], "{news}");
    assert_eq!(find_rest(&events), Rest::Done);
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
}
