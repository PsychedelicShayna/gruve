use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gruve_desk::{Aim, Area, Desk, DeskStop};
use tempfile::TempDir;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::timeout;

use super::*;

const ONE: WorkerId = WorkerId(1);
const LEFT: &str = r#"[{"do":"key","key":"Left"}]"#;
const PICTURE: &str = r#"[{"do":"picture"}]"#;

struct Room {
    is_broken: bool,
    folder: TempDir,
}

#[derive(Clone)]
struct PlayedDesk(Arc<Room>);

impl Desk for PlayedDesk {
    fn aim(&self) -> Option<Aim> {
        Some(Aim {
            window: 1,
            process: None,
            program: "firefox".to_owned(),
            class: "Firefox".to_owned(),
            title: String::new(),
            area: Area {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
            runs_terminal: false,
            asks_password: false,
        })
    }

    fn check(&self, _: &[Step]) -> Result<(), DeskStop> {
        Ok(())
    }

    fn run(&mut self, _: &Aim, steps: &[Step], _: &AtomicBool) -> Result<Vec<Picture>, DeskStop> {
        if self.0.is_broken {
            return Err(DeskStop::Stopped { done: 0 });
        }
        if !steps.contains(&Step::Picture) {
            return Ok(Vec::new());
        }
        let png = self.0.folder.path().join("picture.png");
        fs::write(&png, "a picture").unwrap();
        Ok(vec![Picture {
            png,
            jpeg: b"small".to_vec(),
            width: 1,
            height: 1,
            jpeg_shrunk: 1,
            complete: true,
        }])
    }
}

/// What the scouts were given, and how each of them tells its news.
#[derive(Default)]
struct Scouts {
    given: Vec<(String, Vec<Vec<u8>>)>,
    tells: Vec<Arc<Tell>>,
    dropped: usize,
}

struct Played(Arc<Mutex<Scouts>>);

impl Worker for Played {
    fn give(&self, task: Task) {
        self.0
            .lock()
            .unwrap()
            .given
            .push((task.task, task.pictures));
    }
}

impl Drop for Played {
    fn drop(&mut self) {
        self.0.lock().unwrap().dropped += 1;
    }
}

struct Scene {
    work: Work,
    room: Arc<Room>,
    scouts: Arc<Mutex<Scouts>>,
    news: UnboundedReceiver<Arrived>,
    /// Without it the news would go nowhere.
    _inputs: mpsc::UnboundedSender<Arrived>,
}

fn begin_in(is_broken: bool) -> Scene {
    let (inputs, news) = mpsc::unbounded_channel();
    let room = Arc::new(Room {
        is_broken,
        folder: tempfile::tempdir().unwrap(),
    });
    let desk = PlayedDesk(room.clone());
    let scouts = Arc::new(Mutex::new(Scouts::default()));
    let known = scouts.clone();
    let helpers = Helpers {
        desktop: Some(Arc::new(
            move || Ok(Box::new(desk.clone()) as Box<dyn Desk>),
        )),
        scouts: Some(Box::new(move |tell| {
            known.lock().unwrap().tells.push(Arc::new(tell));
            Box::new(Played(known.clone()))
        })),
        players: None,
    };
    let mut work = Work::new(helpers, inputs.downgrade(), Clock::start());
    work.note_window(UttId(1));
    Scene {
        work,
        room,
        scouts,
        news,
        _inputs: inputs,
    }
}

fn begin() -> Scene {
    begin_in(false)
}

fn job(cause: u64, task: &str, steps: &str) -> NewJob {
    NewJob {
        orders: vec![UttId(1)],
        task: task.to_owned(),
        steps: serde_json::from_str(steps).unwrap(),
        cause,
    }
}

impl Scene {
    fn start(&mut self, cause: u64, task: &str, steps: &str) -> Vec<Caused> {
        self.work.start(ONE, Kind::Scout, job(cause, task, steps))
    }

    fn tell(&self, scout: usize, news: News) {
        let tell = self.scouts.lock().unwrap().tells[scout].clone();
        tell(news);
    }

    fn report(&self, scout: usize, report: &str) {
        let (outcome, report) = (Outcome::Finished, report.to_owned());
        self.tell(scout, News::Ended { outcome, report });
    }

    /// Takes the next news as the conversation does.
    async fn take(&mut self) -> Vec<Caused> {
        let next = timeout(Duration::from_secs(10), self.news.recv()).await;
        match next.expect("nothing comes").unwrap().input {
            Input::Worked(ended) => self.work.note_steps(ended),
            Input::Scouted(scouted) => self.work.note_news(scouted),
            _ => panic!("this is not about work"),
        }
    }

    fn list_tasks(&self) -> Vec<String> {
        let scouts = self.scouts.lock().unwrap();
        scouts.given.iter().map(|(task, _)| task.clone()).collect()
    }
}

/// Which jobs have ended, and how.
fn read(answers: Vec<Caused>) -> Vec<(u64, Outcome, String)> {
    let read = |(event, cause)| match event {
        Event::WorkerDone {
            outcome, report, ..
        } => (cause, outcome, report),
        other => panic!("this is not an end: {other:?}"),
    };
    answers.into_iter().map(read).collect()
}

#[tokio::test]
async fn a_scout_gets_the_pictures_and_the_report_tells_of_both() {
    let mut scene = begin();
    let answers = scene.start(7, "Find that thread.", PICTURE);
    assert_eq!(answers, []);
    assert_eq!(scene.list_tasks(), [""; 0], "the steps come first");
    assert_eq!(scene.take().await, []);

    let expected = ("Find that thread.".to_owned(), vec![b"small".to_vec()]);
    assert_eq!(scene.scouts.lock().unwrap().given, [expected]);
    let left = fs::read_dir(scene.room.folder.path()).unwrap().count();
    assert_eq!(left, 0, "the picture stays on the disk");

    scene.tell(0, News::Progress("Searching".to_owned()));
    let line = "Searching".to_owned();
    let progress = Event::WorkerProgress { worker: ONE, line };
    assert_eq!(scene.take().await, [(progress, 7)]);

    assert!(scene.work.is_busy());
    scene.report(0, "Here it is.");
    let ended = read(scene.take().await);
    let [(7, Outcome::Finished, report)] = &ended[..] else {
        panic!("{ended:?}");
    };
    assert!(report.ends_with("\n\nHere it is."), "{report}");
    assert!(!report.contains("nobody has seen it"), "{report}");
    assert!(!scene.work.is_busy());
}

#[tokio::test]
async fn jobs_end_in_their_order() {
    let mut scene = begin();
    scene.start(1, "First.", "[]");
    let more = scene.work.begin(ONE, job(2, "Second.", "[]"));
    assert_eq!(more, []);
    assert_eq!(scene.work.begin(ONE, job(3, "", LEFT)), []);
    let empty = scene.work.begin(ONE, job(4, "", "[]"));
    assert_eq!(
        empty,
        [],
        "the machine would take it for the end of all of them"
    );
    assert_eq!(scene.list_tasks(), ["First.", "Second."]);

    // The keys are pressed while the scout still reads.
    assert_eq!(scene.take().await, []);
    scene.report(0, "One.");
    let first = (1, Outcome::Finished, "One.".to_owned());
    assert_eq!(read(scene.take().await), [first]);
    scene.report(0, "Two.");
    let ended = read(scene.take().await);
    let causes: Vec<_> = ended.iter().map(|(cause, ..)| *cause).collect();
    assert_eq!(causes, [2, 3, 4]);
    assert_eq!(ended[2].1, Outcome::Failed);
    assert_eq!(ended[0].2, "Two.");
    assert_eq!(scene.scouts.lock().unwrap().tells.len(), 1);
}

#[tokio::test]
async fn a_task_waits_for_the_steps_of_the_job_before_it() {
    let mut scene = begin();
    scene.start(1, "First.", LEFT);
    scene.work.begin(ONE, job(2, "Second.", "[]"));
    assert_eq!(scene.list_tasks(), [""; 0]);
    scene.take().await;
    assert_eq!(scene.list_tasks(), ["First.", "Second."]);
}

#[tokio::test]
async fn a_task_is_not_begun_if_its_steps_fail() {
    let mut scene = begin_in(true);
    scene.start(1, "Read the page.", LEFT);
    let ended = read(scene.take().await);
    assert_eq!(ended.len(), 1);
    assert_ne!(ended[0].1, Outcome::Finished);
    assert!(
        ended[0].2.ends_with(" The task was not begun."),
        "{ended:?}"
    );
    assert_eq!(scene.list_tasks(), [""; 0]);
}

#[tokio::test]
async fn nobody_hears_of_a_scout_that_was_stopped() {
    let mut scene = begin();
    scene.start(1, "First.", "[]");
    scene.work.stop(ONE);
    assert_eq!(scene.scouts.lock().unwrap().dropped, 1);
    assert!(!scene.work.is_busy());

    let two = WorkerId(2);
    scene.work.start(two, Kind::Scout, job(2, "Second.", "[]"));
    scene.report(0, "Too late.");
    assert_eq!(scene.take().await, []);
    assert!(scene.work.is_busy());
    scene.report(1, "Two.");
    let second = (2, Outcome::Finished, "Two.".to_owned());
    assert_eq!(read(scene.take().await), [second]);
}

/// The machine stops a worker too when nobody can give it more work.
#[tokio::test]
async fn a_scout_that_rests_goes_when_it_is_not_needed() {
    let mut scene = begin();
    scene.start(1, "Look it up.", "[]");
    scene.report(0, "It opens at nine.");
    assert_eq!(scene.take().await.len(), 1);
    assert_eq!(scene.scouts.lock().unwrap().dropped, 0);
    scene.work.stop(ONE);
    assert_eq!(scene.scouts.lock().unwrap().dropped, 1);
}

#[tokio::test]
async fn no_scout_starts_for_a_worker_that_was_stopped() {
    let mut scene = begin();
    scene.start(1, "First.", PICTURE);
    // The steps have ended, and nobody has heard of it yet.
    let ended = timeout(Duration::from_secs(10), scene.news.recv()).await;
    scene.work.stop(ONE);
    let Input::Worked(ended) = ended.unwrap().unwrap().input else {
        panic!("this is not about steps");
    };
    let ended = read(scene.work.note_steps(ended));
    assert!(
        ended[0].2.ends_with(" The task was not begun."),
        "{ended:?}"
    );
    assert_eq!(scene.list_tasks(), [""; 0]);
    assert!(!scene.work.is_busy());
}

#[tokio::test]
async fn letting_go_of_the_keys_does_not_stop_a_scout() {
    let mut scene = begin();
    scene.start(1, "First.", "[]");
    scene.work.stop_steps();
    scene.report(0, "One.");
    let first = (1, Outcome::Finished, "One.".to_owned());
    assert_eq!(read(scene.take().await), [first]);
}

#[tokio::test]
async fn only_a_scout_can_do_a_task() {
    let mut scene = begin();
    let answers = scene.work.start(ONE, Kind::Hands, job(1, "Read.", "[]"));
    assert_eq!(
        read(answers),
        [(1, Outcome::Failed, ONLY_SCOUTS.to_owned())]
    );
    assert_eq!(scene.list_tasks(), [""; 0]);
}

#[tokio::test]
async fn hands_do_the_steps_beside_a_task_and_say_that_it_was_left_out() {
    let mut scene = begin();
    let answers = scene
        .work
        .start(ONE, Kind::Hands, job(1, "Press left.", LEFT));
    assert_eq!(answers, []);
    let ended = read(scene.take().await);
    assert_eq!((ended[0].0, ended[0].1), (1, Outcome::Finished));
    assert!(ended[0].2.ends_with(ONLY_STEPS), "{ended:?}");

    // The next job of the same worker has no task, so nothing was left out.
    assert_eq!(scene.work.begin(ONE, job(2, "", LEFT)), []);
    let ended = read(scene.take().await);
    assert!(!ended[0].2.contains(ONLY_STEPS), "{ended:?}");
    assert_eq!(scene.list_tasks(), [""; 0]);
}
