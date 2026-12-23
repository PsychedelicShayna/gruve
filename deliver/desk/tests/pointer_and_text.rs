//! Typing, clicking and scrolling.

mod private_display;

use std::process::Command;
use std::thread::{self, sleep};
use std::time::Duration;

use gruve_desk::{Desk, DeskStop};
use private_display::{PrivateDisplay, Reached, TestWindow, run, run_in};
use x11rb::protocol::xproto::*;
use xkeysym::Keysym;

fn typed(window: &TestWindow) -> String {
    window
        .collect()
        .into_iter()
        .filter_map(|event| match event {
            Reached::Key { text, .. } if text != '\0' => Some(text),
            _ => None,
        })
        .collect()
}

fn set_layout(display: &PrivateDisplay, layout: &str) {
    let status = Command::new("setxkbmap")
        .args(["-display", &display.name, layout])
        .status()
        .expect("the tests need setxkbmap");
    assert!(status.success());
}

#[test]
fn text_arrives_letter_by_letter_on_different_layouts() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Editor", 0);
    let mut desk = display.desk();

    for (layout, text) in [
        ("us", r#"Hello, World! 1+1=2 (a/b) "x" ~me@here"#),
        ("de", "Grüße, 5 € für {alles} @ 3/4?"),
        ("ru", "Привет, мир!"),
    ] {
        set_layout(&display, layout);
        window.collect();

        let steps = serde_json::json!([{ "do": "text", "text": text }]).to_string();
        run(&mut desk, &steps).unwrap();

        assert_eq!(typed(&window), text);
        assert!(!window.is_anything_held());
    }
}

#[test]
fn text_is_right_even_if_the_keyboard_on_the_table_has_a_layout_of_its_own() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Editor", 0);
    set_layout(&display, "us");
    let keyboard = window.open_keyboard();
    let status = Command::new("setxkbmap")
        .args(["-display", &display.name, "-device"])
        .args([&keyboard.device.to_string(), "de"])
        .status()
        .unwrap();
    assert!(status.success());
    keyboard.press_and_release(&window, window.keycode_of(Keysym::x));
    window.collect();

    run(
        &mut display.desk(),
        r#"[{"do":"text","text":"lazy (yes)"}]"#,
    )
    .unwrap();

    assert_eq!(typed(&window), "lazy (yes)");
}

#[test]
fn shortcuts_and_shifted_keys_carry_their_modifiers() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Editor", 0);
    let mut desk = display.desk();

    run(
        &mut desk,
        r#"[{"do":"key","key":"ctrl+l"},{"do":"key","key":"Q"},{"do":"key","key":"Page_Down"}]"#,
    )
    .unwrap();

    let names: Vec<String> = window
        .collect()
        .into_iter()
        .filter_map(|event| match event {
            Reached::Key { name, .. } => Some(name),
            _ => None,
        })
        .collect();
    assert_eq!(names, ["Control_L", "l", "Shift_L", "Q", "Next"]);
}

#[test]
fn text_is_refused_while_caps_lock_is_on() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Editor", 0);
    let caps_lock = window.keycode_of(Keysym::Caps_Lock);
    window.fake(KEY_PRESS_EVENT, caps_lock, 0, 0, 0);
    window.fake(KEY_RELEASE_EVENT, caps_lock, 0, 0, 0);
    window.collect();

    let stop = run(&mut display.desk(), r#"[{"do":"text","text":"hello"}]"#).unwrap_err();

    assert!(matches!(stop, DeskStop::Refused(_)), "{stop:?}");
    assert!(window.collect().is_empty());
}

#[test]
fn clicks_and_the_wheel_land_in_the_aimed_window() {
    let display = PrivateDisplay::start();
    let left = display.open_window("Left", 0);
    let right = display.open_window("Right", 0);
    left.fake(MOTION_NOTIFY_EVENT, 0, 50, 400, 0);
    display.arrange(r#"[class="Right"] focus"#);
    let mut desk = display.desk();
    assert_eq!(desk.aim().unwrap().window, right.id);

    run(&mut desk, r#"[{"do":"scroll","lines":2},{"do":"scroll","lines":-1},{"do":"click","x":7,"y":9,"button":3}]"#)
        .unwrap();

    let buttons = |window: &TestWindow| -> Vec<Reached> {
        window
            .collect()
            .into_iter()
            .filter(|event| matches!(event, Reached::Button { .. }))
            .collect()
    };
    let reached = buttons(&right);
    assert!(matches!(
        reached[..],
        [
            Reached::Button { button: 5, .. },
            Reached::Button { button: 5, .. },
            Reached::Button { button: 4, .. },
            Reached::Button {
                button: 3,
                x: 7,
                y: 9
            },
        ]
    ));
    assert!(buttons(&left).is_empty());
}

#[test]
fn the_wheel_never_turns_in_another_window_after_a_small_shake() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Page", 0);
    let mut desk = display.desk();
    let aim = desk.aim().unwrap();
    let corner = Rectangle {
        x: aim.area.x as i16,
        y: aim.area.y as i16,
        width: 100,
        height: 100,
    };
    let above = TestWindow::open_above(&display.name, 0xffffff, corner);
    window.fake(MOTION_NOTIFY_EVENT, 0, corner.x + 103, corner.y + 50, 0);

    thread::scope(|scope| {
        scope.spawn(|| {
            sleep(Duration::from_millis(100));
            window.fake(MOTION_NOTIFY_EVENT, 0, corner.x + 97, corner.y + 50, 0);
        });
        let steps = r#"[{"do":"wait","ms":300},{"do":"scroll","lines":3}]"#;
        run_in(&mut desk, &aim, steps).unwrap();
    });

    assert!(above.collect().is_empty());
    assert_eq!(window.collect().len(), 3);
}

#[test]
fn a_click_never_hits_what_lies_on_top() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Page", 0);
    let mut desk = display.desk();
    let area = desk.aim().unwrap().area;
    let corner = Rectangle {
        x: area.x as i16,
        y: area.y as i16,
        width: 100,
        height: 100,
    };
    let above = TestWindow::open_above(&display.name, 0xffffff, corner);

    let covered = run(&mut desk, r#"[{"do":"click","x":50,"y":50}]"#).unwrap_err();
    let outside = run(&mut desk, r#"[{"do":"click","x":5000,"y":50}]"#).unwrap_err();
    run(&mut desk, r#"[{"do":"click","x":150,"y":50}]"#).unwrap();

    assert!(matches!(covered, DeskStop::Refused(_)), "{covered:?}");
    assert!(matches!(outside, DeskStop::Refused(_)), "{outside:?}");
    assert!(above.collect().is_empty());
    assert_eq!(
        window.collect(),
        [Reached::Button {
            button: 1,
            x: 150,
            y: 50
        }]
    );
}

#[test]
fn a_click_off_the_screen_does_not_hit_what_is_at_the_edge() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Floating", 0);
    display.arrange("move position -100 px 20 px");
    let mut desk = display.desk();
    assert_eq!(desk.aim().unwrap().area.x, -100);
    let edge = Rectangle {
        x: 0,
        y: 0,
        width: 20,
        height: 800,
    };
    let panel = TestWindow::open_above(&display.name, 0xffffff, edge);

    let stop = run(&mut desk, r#"[{"do":"click","x":50,"y":50}]"#).unwrap_err();
    run(&mut desk, r#"[{"do":"click","x":150,"y":50}]"#).unwrap();

    assert!(matches!(stop, DeskStop::Refused(_)), "{stop:?}");
    assert!(panel.collect().is_empty());
    assert_eq!(window.collect().len(), 1);
}

#[test]
fn the_wheel_does_not_turn_on_another_screen() {
    let display = PrivateDisplay::start_with(&["-screen", "1", "1280x800x24"]);
    let window = display.open_window("Page", 0);
    let whole = Rectangle {
        x: 0,
        y: 0,
        width: 1280,
        height: 800,
    };
    let elsewhere = TestWindow::open_above(&format!("{}.1", display.name), 0, whole);
    elsewhere
        .connection
        .warp_pointer(x11rb::NONE, elsewhere.root, 0, 0, 0, 0, 640, 400)
        .unwrap();
    elsewhere.collect();

    let stop = run(&mut display.desk(), r#"[{"do":"scroll","lines":2}]"#).unwrap_err();

    assert!(matches!(stop, DeskStop::Refused(_)), "{stop:?}");
    assert!(elsewhere.collect().is_empty() && window.collect().is_empty());
}

#[test]
fn a_click_whose_release_is_held_back_is_no_success() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Page", 0);
    let connection = &window.connection;
    connection
        .grab_button(
            false,
            window.root,
            EventMask::BUTTON_PRESS,
            GrabMode::SYNC,
            GrabMode::ASYNC,
            x11rb::NONE,
            x11rb::NONE,
            ButtonIndex::M2,
            ModMask::ANY,
        )
        .unwrap()
        .check()
        .unwrap();

    let stop = run(
        &mut display.desk(),
        r#"[{"do":"click","x":50,"y":50,"button":2}]"#,
    );
    connection
        .allow_events(Allow::ASYNC_POINTER, x11rb::CURRENT_TIME)
        .unwrap()
        .check()
        .unwrap();

    assert!(matches!(stop, Err(DeskStop::Failed(_))), "{stop:?}");
    assert!(!window.is_anything_held());
}
