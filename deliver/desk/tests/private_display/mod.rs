//! A display of our own for each test: an Xvfb server that shows nothing to anybody, with i3
//! as its window manager. No test ever connects to a display that it did not start.

// Each test file uses a different part of this.
#![allow(dead_code)]

use std::fs;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

use gruve_desk::{Desk, X11Desk};
use tempfile::TempDir;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

const I3_CONFIG: &str =
    "font pango:monospace 8\nfor_window [class=\"Floating\"] floating enable, border none\n";

static NEXT_DISPLAY: AtomicU32 = AtomicU32::new(0);

pub struct PrivateDisplay {
    pub name: String,
    pub folder: TempDir,
    server: Child,
    window_manager: Option<Child>,
}

pub fn wait_for<T>(what: &str, mut find: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if let Some(found) = find() {
            return found;
        }
        sleep(Duration::from_millis(10));
    }
    panic!("no {what} after 10 s");
}

fn start_server() -> (String, Child) {
    loop {
        // Far away from the numbers that people and login screens use.
        let number =
            200 + (std::process::id() * 16 + NEXT_DISPLAY.fetch_add(1, Ordering::Relaxed)) % 20_000;
        let lock = PathBuf::from(format!("/tmp/.X{number}-lock"));
        if lock.exists() {
            continue;
        }

        let name = format!(":{number}");
        let mut server = Command::new("Xvfb")
            .args([&name, "-screen", "0", "1280x800x24", "-nolisten", "tcp"])
            .stderr(Stdio::null())
            .spawn()
            .expect("the tests need Xvfb");

        let is_ours = wait_for("X server", || {
            if server.try_wait().unwrap().is_some() {
                return Some(false);
            }
            let owner: u32 = fs::read_to_string(&lock).ok()?.trim().parse().ok()?;
            x11rb::connect(Some(&name)).ok()?;
            Some(owner == server.id())
        });
        if is_ours {
            return (name, server);
        }
        let _ = server.kill();
        let _ = server.wait();
    }
}

impl PrivateDisplay {
    pub fn start() -> PrivateDisplay {
        let folder = tempfile::tempdir().unwrap();
        let (name, server) = start_server();
        let mut display = PrivateDisplay {
            name,
            folder,
            server,
            window_manager: None,
        };

        let config = display.folder.path().join("i3.config");
        let socket = display.socket();
        fs::write(
            &config,
            format!("{I3_CONFIG}ipc-socket {}\n", socket.display()),
        )
        .unwrap();
        let window_manager = Command::new("i3")
            .arg("-c")
            .arg(config)
            .env("DISPLAY", &display.name)
            .env_remove("I3SOCK")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("the tests need i3");
        display.window_manager = Some(window_manager);
        wait_for("window manager", || socket.exists().then_some(()));

        display
    }

    fn socket(&self) -> PathBuf {
        self.folder.path().join("i3.sock")
    }

    /// Gives i3 a command, for example to move the window in front.
    pub fn arrange(&self, command: &str) {
        let output = Command::new("i3-msg")
            .arg("-s")
            .arg(self.socket())
            .arg(command)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }

    pub fn desk(&self) -> X11Desk {
        X11Desk::open(&self.name).unwrap()
    }

    /// Opens a window in one colour, and waits until it is in front.
    pub fn open_window(&self, class: &str, colour: u32) -> TestWindow {
        let window = TestWindow::open(&self.name, class, colour);
        let desk = self.desk();
        wait_for("window in front", || {
            desk.aim().filter(|aim| aim.window == window.id)
        });
        window
    }
}

impl Drop for PrivateDisplay {
    fn drop(&mut self) {
        for child in self.window_manager.iter_mut().chain([&mut self.server]) {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub struct TestWindow {
    pub connection: RustConnection,
    pub root: u32,
    pub id: u32,
}

impl TestWindow {
    fn create(
        display: &str,
        class: &str,
        colour: u32,
        area: Rectangle,
        floats_above: bool,
    ) -> TestWindow {
        let (connection, screen) = x11rb::connect(Some(display)).unwrap();
        let root = connection.setup().roots[screen].root;
        let id = connection.generate_id().unwrap();
        let look = CreateWindowAux::new()
            .background_pixel(colour)
            .override_redirect(u32::from(floats_above))
            .event_mask(EventMask::KEY_PRESS | EventMask::KEY_RELEASE | EventMask::BUTTON_PRESS);

        connection
            .create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                id,
                root,
                area.x,
                area.y,
                area.width,
                area.height,
                0,
                WindowClass::INPUT_OUTPUT,
                0,
                &look,
            )
            .unwrap();
        let names = format!("{class}\0{class}\0");
        connection
            .change_property8(
                PropMode::REPLACE,
                id,
                AtomEnum::WM_CLASS,
                AtomEnum::STRING,
                names.as_bytes(),
            )
            .unwrap();
        connection.map_window(id).unwrap();
        connection.sync().unwrap();

        TestWindow {
            connection,
            root,
            id,
        }
    }

    pub fn open(display: &str, class: &str, colour: u32) -> TestWindow {
        let area = Rectangle {
            x: 0,
            y: 0,
            width: 400,
            height: 300,
        };
        TestWindow::create(display, class, colour, area, false)
    }
}
