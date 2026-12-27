//! Exercise the real player on its own X server. A locker need not fight to stay on top.

use std::{
    io::Write,
    process::{Child, Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};
use x11rb::{
    connection::Connection,
    protocol::xproto::{
        ConnectionExt, CreateWindowAux, ImageFormat, MapState, PropMode, WindowClass,
    },
    wrapper::ConnectionExt as _,
};

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn eventually(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while !condition() {
        assert!(Instant::now() < deadline, "window did not change state");
        sleep(Duration::from_millis(20));
    }
}

#[test]
fn lock_discards_the_picture_and_late_corrections() {
    exercise_lock(false, false);
    exercise_lock(true, false);
    exercise_lock(true, true);
}

fn exercise_lock(edit: bool, receipts: bool) {
    let display = format!(":{}", 1000 + std::process::id() % 30000);
    let mut server = match Command::new("Xvfb")
        .args([
            &display,
            "-screen",
            "0",
            "800x600x24",
            "-nolisten",
            "tcp",
            "-displayfd",
            "1",
        ])
        .stdout(Stdio::piped())
        .spawn()
    {
        Ok(child) => Process(child),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => panic!("{error}"),
    };
    // Only connect after our own server has claimed this display.
    let mut ready = String::new();
    std::io::BufRead::read_line(
        &mut std::io::BufReader::new(server.0.stdout.take().unwrap()),
        &mut ready,
    )
    .unwrap();
    assert_eq!(format!(":{}", ready.trim()), display);
    let (x, screen) = x11rb::connect(Some(&display)).unwrap();
    let root = x.setup().roots[screen].root;
    let mut player = Process(
        Command::new(env!("CARGO_BIN_EXE_gruve-overlay"))
            .env("DISPLAY", display)
            .env("DBUS_SYSTEM_BUS_ADDRESS", "unix:path=/dev/null")
            .args([if edit { "edit" } else { "play" }, "-"])
            .args(receipts.then_some("--receipts"))
            .stdout(Stdio::piped())
            .stdin(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut send = |event: &str| {
        if edit {
            writeln!(
                player.0.stdin.as_mut().unwrap(),
                r#"{{"active":true,"text":"private words replaced","mark":{{"start":14,"before":"old","after":"replaced"}}}}"#
            ).unwrap();
            return;
        }
        writeln!(
            player.0.stdin.as_mut().unwrap(),
            r#"{{"v":1,"seq":1,"mono_ms":0,"audio":0,"cause":null,"event":{event}}}"#
        )
        .unwrap();
    };
    let begin = r#"{"type":"dictation","active":true}"#;
    let private =
        r#"{"type":"text.segment","seg":2,"rev":2,"text":"private","last":true,"witness":"clear"}"#;
    send(begin);
    send(r#"{"type":"speech.start","seg":1,"sample":0}"#);
    let children = || x.query_tree(root).unwrap().reply().unwrap().children;
    let visible = |id| {
        x.get_window_attributes(id)
            .unwrap()
            .reply()
            .unwrap()
            .map_state
            == MapState::VIEWABLE
    };
    eventually(|| children().into_iter().any(visible));
    let panel = children()[0];
    // A tooltip can disappear between QueryTree and GetWindowAttributes.
    // Vary its lifetime to exercise both sides of that race.
    for delay in 0..40 {
        let tip = x.generate_id().unwrap();
        x.create_window(
            0,
            tip,
            root,
            300,
            300,
            60,
            20,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new().override_redirect(1),
        )
        .unwrap();
        x.map_window(tip).unwrap().check().unwrap();
        sleep(Duration::from_millis(4));
        x.unmap_window(tip).unwrap();
        x.flush().unwrap();
        sleep(Duration::from_micros(delay * 10));
        x.destroy_window(tip).unwrap().check().unwrap();
    }
    sleep(Duration::from_millis(100));
    assert!(visible(panel), "closing a tooltip erased the dictation");

    let locker = x.generate_id().unwrap();
    x.create_window(
        0,
        locker,
        root,
        0,
        0,
        800,
        600,
        0,
        WindowClass::INPUT_OUTPUT,
        0,
        &CreateWindowAux::new().override_redirect(1),
    )
    .unwrap();
    // A full-screen i3 frame can have a managed child missing from _NET_CLIENT_LIST.
    let client = x.generate_id().unwrap();
    x.create_window(
        0,
        client,
        locker,
        0,
        0,
        800,
        600,
        0,
        WindowClass::INPUT_OUTPUT,
        0,
        &CreateWindowAux::new(),
    )
    .unwrap();
    let state = x
        .intern_atom(false, b"WM_STATE")
        .unwrap()
        .reply()
        .unwrap()
        .atom;
    x.change_property32(PropMode::REPLACE, client, state, state, &[1, 0])
        .unwrap();
    x.map_window(client).unwrap();
    x.map_window(locker).unwrap().check().unwrap();
    sleep(Duration::from_millis(200));
    assert!(
        visible(panel),
        "a managed full-screen window erased the dictation"
    );
    x.unmap_window(locker).unwrap();
    x.destroy_window(client).unwrap();
    x.map_window(locker).unwrap().check().unwrap();
    if receipts {
        eventually(|| player.0.try_wait().unwrap().is_some());
        let output = std::io::read_to_string(player.0.stdout.take().unwrap()).unwrap();
        assert_eq!(output.lines().last(), Some("2"));
        assert!(output.lines().all(|s| s == "1" || s == "2"));
        return;
    }
    eventually(|| !visible(panel));
    send(begin);
    send(r#"{"type":"speech.start","seg":2,"sample":0}"#);
    send(private);
    sleep(Duration::from_millis(650));
    assert!(!visible(panel));
    x.destroy_window(locker).unwrap().check().unwrap();
    sleep(Duration::from_millis(150));
    send(private);
    sleep(Duration::from_millis(150));
    assert!(!visible(panel));
    send(begin);
    send(r#"{"type":"speech.start","seg":3,"sample":0}"#);
    if edit {
        sleep(Duration::from_millis(450));
        assert!(
            !visible(panel),
            "a cumulative page redisplayed text after a lock"
        );
        return;
    }
    eventually(|| visible(panel));
    send(r#"{"type":"speech.end","seg":3,"from":0,"to":16000}"#);
    send(r#"{"type":"text.segment","seg":3,"rev":1,"text":"Fresh","last":true,"witness":"clear"}"#);

    // Compare settled pixels on this display, independent of the installed font.
    let pixels = || {
        x.get_image(ImageFormat::Z_PIXMAP, root, 0, 0, 800, 250, u32::MAX)
            .unwrap()
            .reply()
            .unwrap()
            .data
    };
    sleep(Duration::from_millis(1500));
    let fresh = pixels();
    assert!(fresh.iter().any(|byte| *byte != 0));
    send(private);
    sleep(Duration::from_millis(500));
    assert!(
        pixels() == fresh,
        "a late correction changed the fresh words"
    );
    // A snapshot after a gap can mean the dictation ended while we were behind.
    writeln!(
        player.0.stdin.as_mut().unwrap(),
        "{}",
        include_str!("../../../core/events/tests/examples/snapshot.jsonl").trim()
    )
    .unwrap();
    eventually(|| !visible(panel));
}
