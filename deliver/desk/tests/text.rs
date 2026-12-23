//! Typing on different keyboard layouts.

mod private_display;

use std::process::Command;

use gruve_desk::DeskStop;
use private_display::{PrivateDisplay, Reached, TestWindow, run};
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
