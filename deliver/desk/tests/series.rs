//! Exact timing, and every reason to stop, on a display that nobody sees.

mod private_display;

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, sleep};
use std::time::{Duration, Instant};

use gruve_desk::{Desk, DeskStop};
use gruve_events::Step;
use private_display::{PrivateDisplay, Reached, TestWindow, run, run_in, wait_for};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use xkeysym::Keysym;

const GREEN: u32 = 0x00c000;
const RED: u32 = 0xc00000;
const TEN_SLOW_PRESSES: &str = r#"[{"do":"key","key":"Left","times":10,"gap_ms":100}]"#;

/// Runs ten slow presses, and `interfere` in the middle of them.
fn interrupt(display: &PrivateDisplay, interfere: impl FnOnce() + Send) -> DeskStop {
    let mut desk = display.desk();
    let aim = desk.aim().unwrap();
    thread::scope(|scope| {
        scope.spawn(move || {
            sleep(Duration::from_millis(350));
            interfere();
        });
        run_in(&mut desk, &aim, TEN_SLOW_PRESSES).unwrap_err()
    })
}

/// The presses that arrived are exactly those that were counted, and nothing stays down.
fn assert_stopped_cleanly(window: &TestWindow, done: u16) {
    assert!((3..=5).contains(&done), "stopped after {done}");
    assert_eq!(window.times_of("Left").len(), usize::from(done));
    assert!(!window.is_anything_held());
}

/// Three presses 250 ms apart, and a picture 250 ms later. Returns the largest error in
/// milliseconds, and whether the picture shows what was on the screen at its moment.
fn press_three_times_and_look() -> (u32, bool) {
    let display = PrivateDisplay::start();
    let window = display.open_window("Video", RED);
    let mut desk = display.desk();
    let aim = desk.aim().unwrap();
    let steps = r#"[{"do":"key","key":"Left","times":3,"gap_ms":250},{"do":"wait","ms":250},{"do":"picture"}]"#;

    // The window is green only from 20 ms before the picture is due until 20 ms after.
    let (pictures, times) = thread::scope(|scope| {
        let player = scope.spawn(|| {
            let mut times = Vec::new();
            wait_for("third press", || {
                times.extend(window.times_of("Left"));
                (times.len() == 3).then_some(())
            });
            let pressed = Instant::now();
            sleep(Duration::from_millis(230));
            window.paint(GREEN);
            sleep(Duration::from_millis(270).saturating_sub(pressed.elapsed()));
            window.paint(RED);
            times
        });
        let pictures = run_in(&mut desk, &aim, steps).unwrap();
        (pictures, player.join().unwrap())
    });

    let saved = image::open(&pictures[0].png).unwrap().to_rgb8();
    assert_eq!(saved.dimensions(), (aim.area.width, aim.area.height));
    assert!(pictures[0].complete);
    assert!(!window.is_anything_held());

    let largest_error = times
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs_diff(250))
        .max()
        .unwrap();
    (
        largest_error,
        saved.pixels().all(|pixel| pixel.0 == [0, 0xc0, 0]),
    )
}

#[test]
fn three_presses_and_a_picture_keep_their_time() {
    // A busy machine sometimes stands still for longer than the limit. A desk that is itself
    // late is late every time.
    let is_exact = (0..3).any(|_| {
        let (largest_error, is_picture_in_time) = press_three_times_and_look();
        println!("off by at most {largest_error} ms, picture in time: {is_picture_in_time}");
        largest_error <= 20 && is_picture_in_time
    });
    assert!(is_exact);
}

#[test]
fn a_new_window_in_front_ends_the_series() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Video", RED);
    let mut intruder = None;

    let stop = interrupt(&display, || {
        intruder = Some(TestWindow::open(&display.name, "Intruder", GREEN))
    });

    let DeskStop::FocusChanged { done } = stop else {
        panic!("{stop:?}")
    };
    assert_stopped_cleanly(&window, done);
    let reached = intruder.unwrap().collect();
    assert!(
        !reached
            .iter()
            .any(|event| matches!(event, Reached::Key { .. })),
        "{reached:?}"
    );
}

#[test]
fn a_window_that_is_not_in_front_gets_nothing() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Video", RED);
    let mut desk = display.desk();
    let aim = desk.aim().unwrap();
    let other = display.open_window("Other", GREEN);

    let stop = run_in(&mut desk, &aim, TEN_SLOW_PRESSES).unwrap_err();

    assert_eq!(stop, DeskStop::FocusChanged { done: 0 });
    assert!(window.times_of("Left").is_empty() && other.times_of("Left").is_empty());
}

#[test]
fn presses_of_other_programs_end_the_series_even_with_the_same_key() {
    for keysym in [Keysym::x, Keysym::Left] {
        let display = PrivateDisplay::start();
        let window = display.open_window("Video", RED);
        let other = TestWindow::open_above(
            &display.name,
            GREEN,
            Rectangle {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
        );
        let key = window.keycode_of(keysym);

        let stop = interrupt(&display, || {
            other.fake(KEY_PRESS_EVENT, key, 0, 0, 0);
            other.fake(KEY_RELEASE_EVENT, key, 0, 0, 0);
        });

        let DeskStop::PersonActed { done } = stop else {
            panic!("{stop:?}")
        };
        let foreign = usize::from(keysym == Keysym::Left);
        assert!((3..=5).contains(&done));
        assert_eq!(window.times_of("Left").len(), usize::from(done) + foreign);
        assert!(!window.is_anything_held());
    }
}

#[test]
fn a_real_keyboard_ends_the_series() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Video", RED);
    let keyboard = window.open_keyboard();
    let key = window.keycode_of(Keysym::Shift_L);

    let stop = interrupt(&display, || {
        keyboard.press_and_release(&window, key);
    });

    let DeskStop::PersonActed { done } = stop else {
        panic!("{stop:?}")
    };
    assert_stopped_cleanly(&window, done);
}

#[test]
fn a_moved_mouse_ends_the_series_but_a_shaken_desk_does_not() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Video", RED);
    window.fake(MOTION_NOTIFY_EVENT, 0, 300, 300, 0);

    let mut desk = display.desk();
    let aim = desk.aim().unwrap();
    thread::scope(|scope| {
        scope.spawn(|| {
            sleep(Duration::from_millis(100));
            window.fake(MOTION_NOTIFY_EVENT, 0, 304, 298, 0);
        });
        run_in(
            &mut desk,
            &aim,
            r#"[{"do":"key","key":"Left","times":3,"gap_ms":100}]"#,
        )
        .unwrap();
    });
    assert_eq!(window.times_of("Left").len(), 3);

    let stop = interrupt(&display, || {
        window.fake(MOTION_NOTIFY_EVENT, 0, 350, 300, 0)
    });
    let DeskStop::PersonActed { done } = stop else {
        panic!("{stop:?}")
    };
    assert_stopped_cleanly(&window, done);
}

#[test]
fn the_stop_flag_ends_a_long_wait_at_once() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Video", RED);
    let mut desk = display.desk();
    let aim = desk.aim().unwrap();
    let steps: Vec<Step> =
        serde_json::from_str(r#"[{"do":"key","key":"Left"},{"do":"wait","ms":5000}]"#).unwrap();
    let stop = AtomicBool::new(false);

    let (result, delay) = thread::scope(|scope| {
        let stopped_at = scope.spawn(|| {
            sleep(Duration::from_millis(300));
            stop.store(true, Ordering::Relaxed);
            Instant::now()
        });
        let result = desk.run(&aim, &steps, &stop);
        let ended_at = Instant::now();
        (
            result,
            ended_at.saturating_duration_since(stopped_at.join().unwrap()),
        )
    });

    println!("stopped {delay:?} after the flag");
    assert_eq!(result.unwrap_err(), DeskStop::Stopped { done: 1 });
    assert!(delay < Duration::from_millis(50), "{delay:?}");
    assert!(!window.is_anything_held());
}

#[test]
fn the_stop_flag_counts_even_if_the_server_was_busy() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Editor", RED);
    let mut desk = display.desk();
    let aim = desk.aim().unwrap();
    let text = "x".repeat(200);
    let steps = [Step::Text { text }];

    // Another program holds the server, and the flag is set meanwhile. Each round catches the
    // desk at a different moment, among them the one right before a press.
    for round in 0..20 {
        let stop = AtomicBool::new(false);
        window.collect();

        let (result, before) = thread::scope(|scope| {
            let holder = scope.spawn(|| {
                sleep(Duration::from_millis(40) + Duration::from_micros(700 * round));
                window.connection.grab_server().unwrap();
                let before = window.times_of("x").len();
                sleep(Duration::from_millis(20));
                stop.store(true, Ordering::Relaxed);
                window.connection.ungrab_server().unwrap();
                window.connection.flush().unwrap();
                before
            });
            (desk.run(&aim, &steps, &stop), holder.join().unwrap())
        });

        assert!(before > 0);
        assert_eq!(
            result.unwrap_err(),
            DeskStop::Stopped {
                done: before as u16
            }
        );
        assert!(window.times_of("x").is_empty());
    }
}

#[test]
fn a_program_that_holds_the_keyboard_gets_no_keys() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Video", RED);
    // A lock screen does this. The window behind it stays the active one.
    let lock = TestWindow::open_above(
        &display.name,
        0,
        Rectangle {
            x: 0,
            y: 0,
            width: 1280,
            height: 800,
        },
    );
    let grab = lock.connection.grab_keyboard(
        true,
        lock.id,
        x11rb::CURRENT_TIME,
        GrabMode::ASYNC,
        GrabMode::ASYNC,
    );
    assert_eq!(grab.unwrap().reply().unwrap().status, GrabStatus::SUCCESS);

    let stop = run(&mut display.desk(), TEN_SLOW_PRESSES).unwrap_err();

    assert_eq!(stop, DeskStop::FocusChanged { done: 0 });
    assert!(lock.collect().is_empty() && window.times_of("Left").is_empty());
}

#[test]
fn a_program_that_can_hold_keys_back_gets_none() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Video", RED);
    // The keyboard itself is free, but its keys wait until this program lets them go.
    let grab = window.connection.grab_pointer(
        false,
        window.root,
        EventMask::BUTTON_PRESS,
        GrabMode::ASYNC,
        GrabMode::SYNC,
        x11rb::NONE,
        x11rb::NONE,
        x11rb::CURRENT_TIME,
    );
    assert_eq!(grab.unwrap().reply().unwrap().status, GrabStatus::SUCCESS);

    let stop = run(&mut display.desk(), TEN_SLOW_PRESSES);
    let other = display.open_window("Other", GREEN);
    window
        .connection
        .ungrab_pointer(x11rb::CURRENT_TIME)
        .unwrap();
    window.collect();

    assert_eq!(stop.unwrap_err(), DeskStop::FocusChanged { done: 0 });
    assert!(other.times_of("Left").is_empty());
}

#[test]
fn a_window_that_the_last_press_opens_does_not_spoil_the_series() {
    let display = PrivateDisplay::start();
    let _window = display.open_window("Video", RED);
    let mut desk = display.desk();

    for _ in 0..20 {
        let aim = desk.aim().unwrap();
        run_in(
            &mut desk,
            &aim,
            r#"[{"do":"picture"},{"do":"key","key":"F12"}]"#,
        )
        .unwrap();
        wait_for("something else in front", || {
            (desk.aim().map(|now| now.window) != Some(aim.window)).then_some(())
        });
        display.arrange(r#"[class="Video"] focus"#);
        wait_for("the window again", || {
            (desk.aim().map(|now| now.window) == Some(aim.window)).then_some(())
        });
    }
}

#[test]
fn what_cannot_be_done_is_refused_before_the_first_press() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Video", RED);
    let mut desk = display.desk();

    for steps in [
        r#"[{"do":"key","key":"Left"},{"do":"key","key":"NoSuchKey"}]"#,
        r#"[{"do":"key","key":"Left"},{"do":"key","key":"hyper+a"}]"#,
        r#"[{"do":"key","key":"Left","times":51}]"#,
        r#"[{"do":"key","key":"Left"},{"do":"wait","ms":60001}]"#,
        r#"[{"do":"key","key":"Left"},{"do":"text","text":"two\nlines"}]"#,
        r#"[{"do":"key","key":"Left"},{"do":"text","text":"日"}]"#,
        r#"[{"do":"key","key":"Left"},{"do":"click","x":1,"y":1,"button":9}]"#,
        r#"[{"do":"key","key":"Left"},{"do":"click","x":-1,"y":1}]"#,
    ] {
        let parsed: Vec<Step> = serde_json::from_str(steps).unwrap();
        for stop in [
            desk.check(&parsed).unwrap_err(),
            run(&mut desk, steps).unwrap_err(),
        ] {
            assert!(matches!(stop, DeskStop::Refused(_)), "{steps}: {stop:?}");
        }
    }
    assert!(window.collect().is_empty());
}

#[test]
fn no_input_device_is_added() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Video", RED);
    let list_devices = || {
        let output = std::process::Command::new("xinput")
            .arg("list")
            .env("DISPLAY", &display.name)
            .output()
            .expect("the tests need xinput");
        String::from_utf8(output.stdout).unwrap()
    };
    let before = list_devices();

    let mut desk = display.desk();
    run(
        &mut desk,
        r#"[{"do":"key","key":"Left"},{"do":"click","x":5,"y":5},{"do":"scroll","lines":2}]"#,
    )
    .unwrap();
    let during = thread::scope(|scope| {
        let during = scope.spawn(|| {
            sleep(Duration::from_millis(200));
            list_devices()
        });
        run(
            &mut desk,
            r#"[{"do":"key","key":"Left"},{"do":"wait","ms":600},{"do":"key","key":"Left"}]"#,
        )
        .unwrap();
        during.join().unwrap()
    });
    drop(desk);

    assert!(before.contains("Virtual core XTEST keyboard"));
    assert_eq!(during, before);
    assert_eq!(list_devices(), before);
    assert!(!window.is_anything_held());
}

// Not in `terminals.rs`: a program that has started a terminal counts as one.
#[test]
fn an_ordinary_window_is_no_terminal() {
    let display = PrivateDisplay::start();
    let _window = display.open_window("Page", 0);

    let aim = display.desk().aim().unwrap();

    assert_eq!(aim.class, "Page");
    assert_eq!(aim.process, Some(std::process::id()));
    assert!(!aim.runs_terminal && !aim.asks_password);
}
