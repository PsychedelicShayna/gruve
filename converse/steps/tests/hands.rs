//! Jobs against a desktop that is only played.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use gruve_desk::{Aim, Area, Desk, DeskStop, Picture};
use gruve_events::{Outcome, Step, UttId, WorkerId};
use gruve_steps::{Ended, Hands};

const PRESSES: &str = r#"[{"do":"key","key":"Left","times":3}]"#;
const NOT_IN_FRONT: &str =
    "The window that was in front when the order began is not in front any more. Nothing was done.";

#[derive(Default)]
struct Played {
    in_front: Option<Aim>,
    /// What was done, with the window that it was done in.
    done: Vec<(u32, Vec<Step>)>,
    /// A series goes on until somebody stops it.
    is_slow: bool,
    /// The next series ends like this.
    end: Option<DeskStop>,
    connections: usize,
    /// Looking at the window takes this long.
    look: Duration,
    /// The window becomes this during the next series.
    becomes: Option<Aim>,
    /// The next series breaks the thread.
    panics: bool,
    is_unreachable: bool,
    /// What the desk says about a series before anything is done.
    refuses: Option<String>,
}

#[derive(Clone, Default)]
struct Desktop(Arc<Mutex<Played>>);

impl Desk for Desktop {
    fn aim(&self) -> Option<Aim> {
        let look = self.0.lock().unwrap().look;
        sleep(look);
        self.0.lock().unwrap().in_front.clone()
    }

    fn check(&self, _: &[Step]) -> Result<(), DeskStop> {
        let refuses = self.0.lock().unwrap().refuses.clone();
        refuses.map_or(Ok(()), |why| Err(DeskStop::Refused(why)))
    }

    fn run(
        &mut self,
        aim: &Aim,
        steps: &[Step],
        stop: &AtomicBool,
    ) -> Result<Vec<Picture>, DeskStop> {
        let is_slow = {
            let mut played = self.0.lock().unwrap();
            played.done.push((aim.window, steps.to_vec()));
            if let Some(window) = played.becomes.take() {
                played.in_front = Some(window);
            }
            if played.panics {
                drop(played);
                panic!("a test wants this");
            }
            if let Some(end) = played.end.take() {
                return Err(end);
            }
            played.is_slow
        };
        if !is_slow {
            return Ok(Vec::new());
        }
        while !stop.load(Ordering::Relaxed) {
            sleep(Duration::from_millis(1));
        }
        Err(DeskStop::Stopped { done: 1 })
    }
}

fn window(number: u32) -> Aim {
    Aim {
        window: number,
        process: Some(number * 10),
        program: "firefox".to_owned(),
        class: "Firefox".to_owned(),
        title: String::new(),
        area: Area {
            x: 0,
            y: 0,
            width: 800,
            height: 600,
        },
        runs_terminal: false,
        asks_password: false,
    }
}

impl Desktop {
    fn change(&self, change: impl FnOnce(&mut Played)) {
        change(&mut self.0.lock().unwrap());
    }

    fn show(&self, window: Option<Aim>) {
        self.change(|it| it.in_front = window);
    }

    fn count_series(&self) -> usize {
        self.0.lock().unwrap().done.len()
    }

    fn wait_for_series(&self, count: usize) {
        let started = Instant::now();
        while self.count_series() < count {
            assert!(started.elapsed() < Duration::from_secs(5));
            sleep(Duration::from_millis(1));
        }
    }
}

fn begin(in_front: Option<Aim>) -> (Desktop, Hands, Receiver<Ended>) {
    let desktop = Desktop::default();
    desktop.show(in_front);
    let (sender, ends) = channel();
    let to_open = desktop.clone();
    let open = move || {
        let mut played = to_open.0.lock().unwrap();
        if played.is_unreachable {
            return Err(DeskStop::Failed("no display".to_owned()));
        }
        played.connections += 1;
        Ok(Box::new(to_open.clone()) as Box<dyn Desk>)
    };
    let hands = Hands::new(Arc::new(open), move |ended| sender.send(ended).unwrap());
    (desktop, hands, ends)
}

fn read(steps: &str) -> Vec<Step> {
    serde_json::from_str(steps).unwrap()
}

fn next(ends: &Receiver<Ended>) -> (u32, Outcome, String) {
    let ended = ends.recv_timeout(Duration::from_secs(5)).unwrap();
    (ended.worker.0, ended.outcome, ended.report)
}

fn note(hands: &mut Hands, order: u64) {
    hands.note_window(UttId(order));
    // Looking takes a moment, and a test changes the window right after.
    sleep(Duration::from_millis(50));
}

#[test]
fn steps_are_done_in_the_window_of_their_order() {
    let (desktop, mut hands, ends) = begin(Some(window(1)));
    note(&mut hands, 1);
    hands.begin(WorkerId(1), &[UttId(1)], read(PRESSES));
    let done = (1, Outcome::Finished, "3 key presses done.".to_owned());
    assert_eq!(next(&ends), done);
    assert_eq!(desktop.0.lock().unwrap().done, [(1, read(PRESSES))]);
}

#[test]
fn another_window_gets_nothing() {
    let (desktop, mut hands, ends) = begin(Some(window(1)));
    note(&mut hands, 1);
    let declined = |worker: u32| (worker, Outcome::Failed, NOT_IN_FRONT.to_owned());

    desktop.show(Some(window(2)));
    hands.begin(WorkerId(1), &[UttId(1)], read(PRESSES));
    assert_eq!(next(&ends), declined(1));

    // The same number, but another program or another kind of window has it now.
    let (process, class) = (Some(99), "Navigator".to_owned());
    for other in [
        Aim {
            process,
            ..window(1)
        },
        Aim { class, ..window(1) },
    ] {
        desktop.show(Some(other));
        hands.begin(WorkerId(2), &[UttId(1)], read(PRESSES));
        assert_eq!(next(&ends), declined(2));
    }

    desktop.show(None);
    hands.begin(WorkerId(3), &[UttId(1)], read(PRESSES));
    assert_eq!(next(&ends), declined(3));
    assert_eq!(desktop.count_series(), 0);
}

#[test]
fn nobody_knows_the_window_of_an_order_that_was_not_noted() {
    let (desktop, mut hands, ends) = begin(None);
    note(&mut hands, 1);
    desktop.show(Some(window(1)));
    for (worker, order) in [(1, 1), (2, 5)] {
        hands.begin(WorkerId(worker), &[UttId(order)], read(PRESSES));
        let (_, outcome, report) = next(&ends);
        assert_eq!(outcome, Outcome::Failed);
        assert!(report.contains("does not know which window"), "{report}");
    }
    assert_eq!(desktop.count_series(), 0);
}

#[test]
fn what_was_seen_too_late_does_not_count() {
    let (desktop, mut hands, ends) = begin(Some(window(1)));
    desktop.change(|it| it.look = Duration::from_millis(400));
    hands.note_window(UttId(1));
    sleep(Duration::from_millis(100));
    // This one is in front once the display answers.
    desktop.show(Some(window(2)));
    for wait_ms in [0, 600] {
        sleep(Duration::from_millis(wait_ms));
        hands.begin(WorkerId(1), &[UttId(1)], read(PRESSES));
        let (_, outcome, report) = next(&ends);
        assert_eq!(outcome, Outcome::Failed);
        assert!(report.contains("does not know which window"), "{report}");
    }
    assert_eq!(desktop.count_series(), 0);
}

#[test]
fn the_target_is_checked_again_after_a_wait() {
    // Steps that do nothing do not hide the wait.
    for wait in [
        r#"{"do":"wait","ms":900}"#,
        r#"{"do":"scroll","lines":0},{"do":"key","key":"Left","times":0},{"do":"wait","ms":900}"#,
    ] {
        let (desktop, mut hands, ends) = begin(Some(window(1)));
        note(&mut hands, 1);
        let becomes = Some(window(2));
        desktop.change(|it| it.becomes = becomes);
        let steps = format!(r#"[{wait},{{"do":"key","key":"Left"}}]"#);
        hands.begin(WorkerId(1), &[UttId(1)], read(&steps));
        let (_, outcome, report) = next(&ends);
        assert_eq!(outcome, Outcome::Failed);
        assert_eq!(report, NOT_IN_FRONT);
        let waited = (1, read(&format!("[{wait}]")));
        assert_eq!(desktop.0.lock().unwrap().done, [waited]);
    }
}

#[test]
fn an_impossible_series_is_not_even_begun() {
    let (desktop, mut hands, ends) = begin(Some(window(1)));
    note(&mut hands, 1);
    let too_long = "the series would take 70 s".to_owned();
    desktop.change(|it| it.refuses = Some(too_long));
    let steps = r#"[{"do":"wait","ms":900},{"do":"key","key":"Left"}]"#;
    hands.begin(WorkerId(1), &[UttId(1)], read(steps));
    let (_, outcome, report) = next(&ends);
    assert_eq!(outcome, Outcome::Failed);
    assert!(report.contains("would take 70 s"), "{report}");
    assert_eq!(desktop.count_series(), 0);
}

#[test]
fn a_job_ends_even_if_the_thread_breaks() {
    let (desktop, mut hands, ends) = begin(Some(window(1)));
    note(&mut hands, 1);
    desktop.change(|it| it.panics = true);
    for worker in 1..=3 {
        hands.begin(WorkerId(worker), &[UttId(1)], read(PRESSES));
    }
    for worker in 1..=3 {
        let (found, outcome, report) = next(&ends);
        assert_eq!((found, outcome), (worker, Outcome::Failed));
        assert!(report.contains("has failed"), "{report}");
    }
    hands.begin(WorkerId(4), &[UttId(1)], read(PRESSES));
    assert_eq!(next(&ends).0, 4);
}

#[test]
fn old_orders_are_forgotten() {
    let (_, mut hands, ends) = begin(Some(window(1)));
    (1..=40).for_each(|order| hands.note_window(UttId(order)));
    sleep(Duration::from_millis(50));
    hands.begin(WorkerId(1), &[UttId(1)], read(PRESSES));
    assert_eq!(next(&ends).1, Outcome::Failed);
    hands.begin(WorkerId(1), &[UttId(40)], read(PRESSES));
    assert_eq!(next(&ends).1, Outcome::Finished);
}

#[test]
fn a_password_prompt_appearing_during_a_wait_blocks_keys_and_text() {
    for action in [
        r#"{"do":"text","text":"hello"}"#,
        r#"{"do":"key","key":"Return"}"#,
    ] {
        let (desktop, mut hands, ends) = begin(Some(window(1)));
        note(&mut hands, 1);
        desktop.change(|it| {
            it.becomes = Some(Aim {
                asks_password: true,
                ..window(1)
            })
        });
        let steps = format!(r#"[{{"do":"wait","ms":100}},{action}]"#);
        hands.begin(WorkerId(1), &[UttId(1)], read(&steps));
        let (_, outcome, report) = next(&ends);
        assert_eq!(outcome, Outcome::Failed);
        assert!(report.contains("password"), "{report}");
        assert_eq!(desktop.count_series(), 1);
    }
}

#[test]
fn explicit_keys_and_text_run_in_the_target_without_an_approval_round() {
    let (desktop, mut hands, ends) = begin(Some(Aim {
        runs_terminal: true,
        ..window(1)
    }));
    note(&mut hands, 1);
    let steps = read(
        r#"[{"do":"text","text":"hello"},{"do":"key","key":"space"},{"do":"key","key":"Return"}]"#,
    );
    hands.begin(WorkerId(1), &[UttId(1)], steps.clone());
    let (_, outcome, report) = next(&ends);
    assert_eq!(outcome, Outcome::Finished, "{report}");
    assert_eq!(desktop.0.lock().unwrap().done, [(1, steps)]);
}

#[test]
fn a_stop_ends_what_runs_and_what_waits() {
    let (desktop, mut hands, ends) = begin(Some(window(1)));
    desktop.change(|it| it.is_slow = true);
    note(&mut hands, 1);
    let begin = |hands: &mut Hands, worker: u32| {
        hands.begin(WorkerId(worker), &[UttId(1)], read(PRESSES));
    };
    begin(&mut hands, 1);
    begin(&mut hands, 1);
    begin(&mut hands, 2);
    desktop.wait_for_series(1);

    // The other worker's job is not touched, and begins.
    hands.stop(WorkerId(1));
    let stopped = |worker, done| {
        let report = format!("It was stopped after {done} of 3 key presses.");
        (worker, Outcome::Stopped, report)
    };
    assert_eq!(next(&ends), stopped(1, 1));
    assert_eq!(next(&ends), stopped(1, 0));
    desktop.wait_for_series(2);
    hands.stop_all();
    assert_eq!(next(&ends), stopped(2, 1));

    // A worker that was stopped can get new work.
    desktop.change(|it| it.is_slow = false);
    begin(&mut hands, 1);
    assert_eq!(next(&ends).1, Outcome::Finished);
}

#[test]
fn nobody_who_leaves_lets_a_series_run_on() {
    let (desktop, mut hands, ends) = begin(Some(window(1)));
    desktop.change(|it| it.is_slow = true);
    note(&mut hands, 1);
    hands.begin(WorkerId(1), &[UttId(1)], read(PRESSES));
    desktop.wait_for_series(1);
    drop(hands);
    assert_eq!(next(&ends).1, Outcome::Stopped);
}

#[test]
fn a_lost_desktop_is_found_again() {
    let (desktop, mut hands, ends) = begin(Some(window(1)));
    note(&mut hands, 1);
    let failed = DeskStop::Failed("the display is gone".to_owned());
    desktop.change(|it| it.end = Some(failed));
    hands.begin(WorkerId(1), &[UttId(1)], read(PRESSES));
    let (_, outcome, report) = next(&ends);
    assert_eq!(outcome, Outcome::Failed);
    assert!(
        report.starts_with("It failed: the display is gone."),
        "{report}"
    );

    let before = desktop.0.lock().unwrap().connections;
    desktop.change(|it| it.is_unreachable = true);
    hands.begin(WorkerId(1), &[UttId(1)], read(PRESSES));
    assert_eq!(next(&ends).2, "It failed: no display. Nothing was done.");
    desktop.change(|it| it.is_unreachable = false);
    hands.begin(WorkerId(1), &[UttId(1)], read(PRESSES));
    assert_eq!(next(&ends).1, Outcome::Finished);
    assert_eq!(desktop.0.lock().unwrap().connections, before + 1);
}

/// An assistant with two orders in mind does not say for which one it presses keys.
#[test]
fn two_orders_have_to_agree_about_the_window() {
    let (desktop, mut hands, ends) = begin(Some(window(1)));
    note(&mut hands, 1);
    note(&mut hands, 2);
    desktop.show(Some(window(2)));
    note(&mut hands, 3);

    hands.begin(WorkerId(1), &[UttId(3), UttId(2)], read(PRESSES));
    let (_, outcome, report) = next(&ends);
    assert_eq!(outcome, Outcome::Failed);
    assert!(report.contains("began in different windows"), "{report}");
    assert_eq!(desktop.count_series(), 0);

    desktop.show(Some(window(1)));
    hands.begin(WorkerId(1), &[UttId(2), UttId(1)], read(PRESSES));
    assert_eq!(next(&ends).1, Outcome::Finished);
}

#[test]
fn whoever_takes_over_is_left_alone_until_a_new_order() {
    let (desktop, mut hands, ends) = begin(Some(window(1)));
    for order in [1, 2, 3] {
        note(&mut hands, order);
    }
    desktop.change(|it| it.end = Some(DeskStop::PersonActed { done: 1 }));
    // The first series waits until both others are there.
    let look = Duration::from_millis(100);
    desktop.change(|it| it.look = look);
    hands.begin(WorkerId(1), &[UttId(2)], read(PRESSES));
    hands.begin(WorkerId(2), &[UttId(2)], read(PRESSES));
    hands.begin(WorkerId(3), &[UttId(3)], read(PRESSES));
    assert_eq!(next(&ends).1, Outcome::Partly);
    for worker in [2, 3] {
        let (ended, outcome, report) = next(&ends);
        assert_eq!((ended, outcome), (worker, Outcome::Failed));
        assert!(report.starts_with("The person has used"), "{report}");
    }

    // The assistant tries it again, and then they order something new.
    hands.begin(WorkerId(1), &[UttId(2)], read(PRESSES));
    assert!(next(&ends).2.starts_with("The person has used"));
    assert_eq!(desktop.count_series(), 1);
    hands.begin(WorkerId(1), &[UttId(3)], read(PRESSES));
    assert_eq!(next(&ends).1, Outcome::Finished);
}

#[test]
fn the_end_waits_for_every_job() {
    let (desktop, mut hands, ends) = begin(Some(window(1)));
    desktop.change(|it| it.is_slow = true);
    note(&mut hands, 1);
    hands.begin(WorkerId(1), &[UttId(1)], read(PRESSES));
    hands.begin(WorkerId(2), &[UttId(1)], read(PRESSES));
    desktop.wait_for_series(1);
    assert!(hands.finish(Duration::from_secs(5)));
    let ended: Vec<_> = ends.try_iter().map(|it| it.outcome).collect();
    assert_eq!(ended, [Outcome::Stopped; 2]);

    // A display that does not answer keeps nobody waiting for ever.
    let (desktop, mut hands, _ends) = begin(Some(window(1)));
    note(&mut hands, 1);
    desktop.change(|it| it.look = Duration::from_secs(2));
    hands.begin(WorkerId(1), &[UttId(1)], read(PRESSES));
    sleep(Duration::from_millis(50));
    assert!(!hands.finish(Duration::from_millis(100)));
}
