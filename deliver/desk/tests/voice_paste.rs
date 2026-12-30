//! Exercise the actual voice helper on a private Xvfb, including the time
//! between receiving a SelectionNotify and reading its contents.
mod private_display;

use private_display::{PrivateDisplay, TestWindow, wait_for};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;
use x11rb::CURRENT_TIME;
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::*;
use x11rb::wrapper::ConnectionExt as _;
use xkeysym::Keysym;

const BODY: &str = "one ☾\ntwo ";

fn helper(display: &PrivateDisplay) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_gruve-paste"));
    command
        .env("DISPLAY", &display.name)
        .env_remove("WAYLAND_DISPLAY")
        .env("PATH", "/nonexistent"); // No xdotool on the voice path.
    command
}

fn pin(display: &PrivateDisplay, window: &TestWindow) -> String {
    let output = helper(display)
        .args(["--pin", &window.id.to_string()])
        .output()
        .unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn child(window: &TestWindow, visible: bool) -> u32 {
    let c = &window.connection;
    let id = c.generate_id().unwrap();
    c.create_window(
        0,
        id,
        window.id,
        0,
        0,
        10,
        10,
        0,
        WindowClass::INPUT_ONLY,
        0,
        &Default::default(),
    )
    .unwrap();
    if visible {
        c.map_window(id).unwrap();
    }
    c.sync().unwrap();
    id
}

fn focus(window: &TestWindow, id: u32) {
    window
        .connection
        .set_input_focus(InputFocus::PARENT, id, CURRENT_TIME)
        .unwrap()
        .check()
        .unwrap();
}

struct Paste {
    process: Child,
    reply: Receiver<String>,
}

impl Drop for Paste {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Paste {
    fn review(display: &PrivateDisplay, window: &TestWindow) -> Self {
        let mut process = helper(display)
            .args([
                "--review",
                &window.id.to_string(),
                "ctrl-v",
                &pin(display, window),
                &BODY.len().to_string(),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        process
            .stdin
            .as_mut()
            .unwrap()
            .write_all(BODY.as_bytes())
            .unwrap();
        let mut reader = BufReader::new(process.stdout.take().unwrap());
        let (send, reply) = channel();
        std::thread::spawn(move || {
            for _ in 0..2 {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if send.send(line).is_err() {
                    break;
                }
            }
        });
        expect_shortcut(window, false);
        read(
            window,
            window.id,
            convert(window, window.id, b"UTF8_STRING"),
        );
        let paste = Self { process, reply };
        assert_eq!(paste.result(), "review\n");
        assert!(window.times_of("Return").is_empty());
        paste
    }
    fn start(display: &PrivateDisplay, window: &TestWindow, pin: &str, submit: bool) -> Self {
        let method = if submit { "ctrl-shift-v" } else { "ctrl-v" };
        let flag = if submit { "--submit" } else { "--voice" };
        let mut process = helper(display)
            .args([flag, &window.id.to_string(), method, pin])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        process
            .stdin
            .take()
            .unwrap()
            .write_all(BODY.as_bytes())
            .unwrap();
        let mut reader = BufReader::new(process.stdout.take().unwrap());
        let (send, reply) = channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let _ = send.send(line);
        });
        Self { process, reply }
    }

    fn result(&self) -> String {
        self.reply.recv_timeout(Duration::from_secs(5)).unwrap()
    }
}

fn atom(window: &TestWindow, name: &[u8]) -> u32 {
    window
        .connection
        .intern_atom(false, name)
        .unwrap()
        .reply()
        .unwrap()
        .atom
}

fn convert(window: &TestWindow, requestor: u32, kind: &[u8]) -> u32 {
    let c = &window.connection;
    let property = atom(window, b"TEST_DATA");
    c.convert_selection(
        requestor,
        atom(window, b"CLIPBOARD"),
        atom(window, kind),
        property,
        CURRENT_TIME,
    )
    .unwrap()
    .check()
    .unwrap();
    wait_for("selection response", || {
        match c.poll_for_event().unwrap()? {
            Event::SelectionNotify(r) if r.requestor == requestor => {
                assert_eq!(r.property, property);
                Some(property)
            }
            Event::KeyPress(_) => panic!("unexpected key before receipt"),
            _ => None,
        }
    })
}

fn read(window: &TestWindow, id: u32, property: u32) {
    let data = window
        .connection
        .get_property(true, id, property, AtomEnum::ANY, 0, 256)
        .unwrap()
        .reply()
        .unwrap();
    assert_eq!(data.value, BODY.as_bytes());
}

fn expect_shortcut(window: &TestWindow, shifted: bool) {
    let v = window.keycode_of(Keysym::v);
    wait_for("paste shortcut", || {
        match window.connection.poll_for_event().unwrap()? {
            Event::KeyPress(event) if event.detail == v => {
                assert!(event.state.contains(KeyButMask::CONTROL));
                assert_eq!(event.state.contains(KeyButMask::SHIFT), shifted);
                Some(())
            }
            _ => None,
        }
    });
    assert!(!window.is_anything_held());
}

#[test]
fn hidden_requestor_must_consume_text_before_a_single_plain_return() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Draft", 0x123456);
    let id = child(&window, false);
    let paste = Paste::start(&display, &window, &pin(&display, &window), true);
    expect_shortcut(&window, true);
    let formats = convert(&window, id, b"TARGETS");
    window
        .connection
        .delete_property(id, formats)
        .unwrap()
        .check()
        .unwrap();
    let property = convert(&window, id, b"UTF8_STRING");
    assert!(
        paste
            .reply
            .recv_timeout(Duration::from_millis(180))
            .is_err()
    );
    assert!(window.times_of("Return").is_empty());
    read(&window, id, property);
    // The application then asks for another representation on the same
    // property. The first deletion must not authorize Enter ahead of it.
    let second = convert(&window, id, b"text/plain");
    assert!(
        paste
            .reply
            .recv_timeout(Duration::from_millis(180))
            .is_err()
    );
    assert!(window.times_of("Return").is_empty());
    read(&window, id, second);
    assert_eq!(paste.result(), "submitted\n");
    let mut returns = vec![];
    while let Some(event) = window.connection.poll_for_event().unwrap() {
        if let Event::KeyPress(event) = event {
            assert_eq!(event.state, KeyButMask::default());
            returns.push(event.detail);
        }
    }
    assert_eq!(returns, [window.keycode_of(Keysym::Return)]);
    assert!(!window.is_anything_held());
    read(&window, id, convert(&window, id, b"UTF8_STRING"));
    assert!(window.times_of("Return").is_empty());
}

#[test]
fn review_submits_the_existing_paste_only_once_and_keeps_the_clipboard() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Reading", 0x123456);
    let mut paste = Paste::review(&display, &window);
    window.fake(BUTTON_PRESS_EVENT, 5, 0, 0, 0);
    window.fake(BUTTON_RELEASE_EVENT, 5, 0, 0, 0);
    read(
        &window,
        window.id,
        convert(&window, window.id, b"UTF8_STRING"),
    );
    paste
        .process
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"SS")
        .unwrap();
    assert_eq!(paste.result(), "submitted\n");
    assert_eq!(window.times_of("Return").len(), 1);
    read(
        &window,
        window.id,
        convert(&window, window.id, b"UTF8_STRING"),
    );
    assert!(window.times_of("Return").is_empty());
}

#[test]
fn a_client_cannot_confirm_after_a_click_focus_roundtrip_edit_or_disconnection() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Reading", 0x123456);
    let other = child(&window, true);
    for action in ["focus", "key", "click", "closed", "clipboard"] {
        let mut paste = Paste::review(&display, &window);
        match action {
            "focus" => {
                focus(&window, other);
                focus(&window, window.id);
            }
            "key" => {
                let a = window.keycode_of(Keysym::a);
                window.fake(KEY_PRESS_EVENT, a, 0, 0, 0);
                window.fake(KEY_RELEASE_EVENT, a, 0, 0, 0);
            }
            "click" => {
                window.fake(BUTTON_PRESS_EVENT, 1, 0, 0, 0);
                window.fake(BUTTON_RELEASE_EVENT, 1, 0, 0, 0);
            }
            "closed" => {
                drop(paste.process.stdin.take());
            }
            _ => window
                .connection
                .set_selection_owner(window.id, atom(&window, b"CLIPBOARD"), CURRENT_TIME)
                .unwrap()
                .check()
                .unwrap(),
        }
        assert_eq!(paste.result(), "expired\n", "{action}");
        if let Some(input) = paste.process.stdin.as_mut() {
            let _ = input.write_all(b"S");
        }
        assert!(window.times_of("Return").is_empty());
    }
}

#[test]
fn over_pastes_without_enter() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Draft", 0x123456);
    let paste = Paste::start(&display, &window, &pin(&display, &window), false);
    expect_shortcut(&window, false);
    read(
        &window,
        window.id,
        convert(&window, window.id, b"text/plain;charset=utf-8"),
    );
    assert_eq!(paste.result(), "pasted\n");
    assert!(window.times_of("Return").is_empty());
}

#[test]
fn stale_pin_another_child_or_held_modifier_prevents_even_paste() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Draft", 0x123456);
    let original = pin(&display, &window);
    let other = child(&window, true);
    focus(&window, other);
    let stale = Paste::start(&display, &window, &original, true);
    assert_eq!(stale.result(), "");
    focus(&window, window.id);
    let shift = window.keycode_of(Keysym::Shift_L);
    window.fake(KEY_PRESS_EVENT, shift, 0, 0, 0);
    let busy = Paste::start(&display, &window, &original, true);
    assert_eq!(busy.result(), "");
    assert!(window.is_anything_held());
    window.fake(KEY_RELEASE_EVENT, shift, 0, 0, 0);
    let another = display.open_window("Another", 0x332211);
    assert!(
        !helper(&display)
            .args(["--pin", &window.id.to_string()])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(
        Paste::start(&display, &window, &original, true).result(),
        ""
    );
    assert!(another.collect().is_empty());
    assert!(
        window.collect().iter().all(
            |key| !matches!(key, private_display::Reached::Key {name,..} if name != "Shift_L")
        )
    );
}

#[test]
fn a_transfer_without_a_read_never_submits() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Draft", 0x123456);
    let paste = Paste::start(&display, &window, &pin(&display, &window), true);
    expect_shortcut(&window, true);
    convert(&window, window.id, b"UTF8_STRING");
    assert_eq!(paste.result(), "");
    assert!(window.times_of("Return").is_empty());
}

#[test]
fn deleting_an_overwrite_is_not_a_text_receipt() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Draft", 0x123456);
    let paste = Paste::start(&display, &window, &pin(&display, &window), true);
    expect_shortcut(&window, true);
    let property = convert(&window, window.id, b"UTF8_STRING");
    let c = &window.connection;
    c.change_property8(
        PropMode::REPLACE,
        window.id,
        property,
        AtomEnum::STRING,
        b"unrelated",
    )
    .unwrap()
    .check()
    .unwrap();
    c.delete_property(window.id, property)
        .unwrap()
        .check()
        .unwrap();
    assert_eq!(paste.result(), "");
    assert!(window.times_of("Return").is_empty());
}

#[test]
fn any_intervention_between_paste_and_commit_withholds_enter() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Draft", 0x123456);
    let other = child(&window, true);
    for action in ["focus", "key", "click", "clipboard"] {
        let paste = Paste::start(&display, &window, &pin(&display, &window), true);
        expect_shortcut(&window, true);
        let c = &window.connection;
        let property = convert(&window, window.id, b"UTF8_STRING");
        match action {
            "focus" => {
                focus(&window, other);
                focus(&window, window.id);
            }
            "key" => {
                let key = window.keycode_of(Keysym::a);
                window.fake(KEY_PRESS_EVENT, key, 0, 0, 0);
                window.fake(KEY_RELEASE_EVENT, key, 0, 0, 0);
            }
            "click" => {
                window.fake(BUTTON_PRESS_EVENT, 1, 0, 0, 0);
                window.fake(BUTTON_RELEASE_EVENT, 1, 0, 0, 0);
            }
            _ => {}
        }
        read(&window, window.id, property);
        if action == "clipboard" {
            c.set_selection_owner(window.id, atom(&window, b"CLIPBOARD"), CURRENT_TIME)
                .unwrap()
                .check()
                .unwrap();
        }
        assert_eq!(paste.result(), "withheld\n", "{action}");
        assert!(window.times_of("Return").is_empty(), "{action}");
        assert!(!window.is_anything_held());
    }
}
