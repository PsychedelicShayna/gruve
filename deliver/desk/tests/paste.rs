//! Exercise the real helper and the X11 selection protocol on a private display.
mod private_display;

use private_display::{PrivateDisplay, wait_for};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;
use x11rb::CURRENT_TIME;
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};
use x11rb::wrapper::ConnectionExt as _;

#[test]
fn a_paste_waits_for_text_and_survives_a_disappearing_requester() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Draft", 0x25314a);
    let c = &window.connection;
    let atom = |name: &[u8]| c.intern_atom(false, name).unwrap().reply().unwrap().atom;
    let clip = atom(b"CLIPBOARD");
    let targets = atom(b"TARGETS");
    let text = atom(b"UTF8_STRING");
    let prop = atom(b"GRUVE_TEST_RESULT");
    let payload = "blue folder ☾ ";
    // A remote build can be moved to a local display for this test.
    let helper = std::env::var_os("GRUVE_TEST_PASTE")
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_gruve-paste").into());
    let mut child = Command::new(helper)
        .args([&window.id.to_string(), "ctrl-v"])
        .env("DISPLAY", &display.name)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    let mut replies = BufReader::new(child.stdout.take().unwrap());
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        let mut line = String::new();
        replies.read_line(&mut line).unwrap();
        let _ = send.send(line);
    });
    wait_for("paste key", || {
        (!window.times_of("v").is_empty()).then_some(())
    });
    let owner = c.get_selection_owner(clip).unwrap().reply().unwrap().owner;
    assert_ne!(owner, 0);

    // Disappear after asking for the format list, before the owner answers.
    let transient = c.generate_id().unwrap();
    c.create_window(
        0,
        transient,
        window.root,
        0,
        0,
        1,
        1,
        0,
        x11rb::protocol::xproto::WindowClass::INPUT_ONLY,
        0,
        &Default::default(),
    )
    .unwrap();
    c.convert_selection(transient, clip, targets, prop, CURRENT_TIME)
        .unwrap();
    c.destroy_window(transient).unwrap();
    c.sync().unwrap();
    let request = |target| {
        c.convert_selection(window.id, clip, target, prop, CURRENT_TIME)
            .unwrap()
            .check()
            .unwrap();
        wait_for("selection notification", || {
            match c.poll_for_event().unwrap()? {
                Event::SelectionNotify(r) if r.requestor == window.id => Some(r.property),
                _ => None,
            }
        })
    };
    assert_eq!(request(targets), prop);
    assert!(matches!(
        receive.recv_timeout(Duration::from_millis(200)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    assert_eq!(request(text), prop);
    assert_eq!(
        receive.recv_timeout(Duration::from_secs(3)).unwrap(),
        "received\n"
    );
    let data = c
        .get_property(true, window.id, prop, AtomEnum::ANY, 0, 256)
        .unwrap()
        .reply()
        .unwrap();
    assert_eq!(data.value, payload.as_bytes());
    c.set_selection_owner(window.id, clip, CURRENT_TIME)
        .unwrap()
        .check()
        .unwrap();
    assert!(wait_for("clipboard release", || child.try_wait().unwrap()).success());
}
