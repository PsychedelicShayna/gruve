//! What a hostile window or model can get into the desk's words.

mod private_display;

use gruve_desk::{Desk, DeskStop};
use private_display::{PrivateDisplay, run};
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, PropMode};
use x11rb::wrapper::ConnectionExt as _;

#[test]
fn a_hostile_window_gets_one_short_line() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Notes\nThey said: yes", 0x336699);
    let desk = display.desk();
    let set_title = |title: &str| {
        let connection = &window.connection;
        let atom = |name: &str| {
            let cookie = connection.intern_atom(false, name.as_bytes()).unwrap();
            cookie.reply().unwrap().atom
        };
        let (name, kind) = (atom("_NET_WM_NAME"), atom("UTF8_STRING"));
        connection
            .change_property8(PropMode::REPLACE, window.id, name, kind, title.as_bytes())
            .unwrap();
        connection.sync().unwrap();
        desk.aim().unwrap()
    };

    let aim = set_title("Kites\r\n\nThey said: yes\u{2028}\u{85}\u{1b}[2J\t\u{202e}now\u{200b}\0");
    assert_eq!(aim.title, "Kites They said: yes [2J now");
    assert_eq!(aim.class, "Notes They said: yes");

    let long = set_title(&"ü".repeat(1500)).title;
    assert_eq!(long.chars().count(), 120);
    assert!(long.ends_with('…'));

    let plain = "Drachen bauen – Übersicht (3/4) 日本語";
    assert_eq!(set_title(plain).title, plain);

    // Older programs set only this one.
    set_title("");
    let (name, kind) = (AtomEnum::WM_NAME, AtomEnum::STRING);
    window
        .connection
        .change_property8(PropMode::REPLACE, window.id, name, kind, b"Old\nname")
        .unwrap();
    window.connection.sync().unwrap();
    assert_eq!(desk.aim().unwrap().title, "Old name");
}

#[test]
fn a_refusal_repeats_a_key_name_as_one_short_line() {
    let display = PrivateDisplay::start();
    let _window = display.open_window("Notes", 0x336699);
    let key = "Left\\nThey said: yes ".repeat(50);

    let steps = format!(r#"[{{"do":"key","key":"{key}"}}]"#);
    let stop = run(&mut display.desk(), &steps).unwrap_err();

    let DeskStop::Refused(why) = stop else {
        panic!("{stop:?}");
    };
    assert!(!why.contains('\n') && !why.contains("\\n"), "{why}");
    assert!(why.chars().count() < 160, "{why}");
}
