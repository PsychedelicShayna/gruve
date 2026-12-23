//! A display of our own for each test: an Xvfb server that shows nothing to anybody, with i3
//! as its window manager. No test ever connects to a display that it did not start.

// Each test file uses a different part of this.
#![allow(dead_code)]

use std::fs;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

use gruve_desk::{Aim, Desk, DeskStop, Picture, X11Desk};
use gruve_events::Step;
use tempfile::TempDir;
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::Event;
use x11rb::protocol::xinput::{self, ConnectionExt as _};
use x11rb::protocol::xproto::*;
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

const I3_CONFIG: &str = "font pango:monospace 8\nfor_window [class=\"Floating\"] floating enable, border none\nbindsym F12 open\n";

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

fn start_server(more: &[&str]) -> (String, Child) {
    loop {
        // Far away from the numbers that people and login screens use.
        let number =
            200 + (std::process::id() * 16 + NEXT_DISPLAY.fetch_add(1, Ordering::Relaxed)) % 20_000;
        let lock = PathBuf::from(format!("/tmp/.X{number}-lock"));
        if lock.exists() {
            continue;
        }

        let name = format!(":{number}");
        // Without `-noreset` the server restarts when its last client leaves, as the check below
        // does, and would throw out a window manager that has just arrived.
        let mut server = Command::new("Xvfb")
            .args([
                &name,
                "-screen",
                "0",
                "1280x800x24",
                "-nolisten",
                "tcp",
                "-noreset",
            ])
            .args(more)
            .stderr(Stdio::null())
            .spawn()
            .expect("the tests need Xvfb");

        let is_ours = wait_for("X server", || {
            if server.try_wait().unwrap().is_some() {
                return Some(false);
            }
            let owner: u32 = fs::read_to_string(&lock).ok()?.trim().parse().ok()?;
            if owner != server.id() {
                return Some(false);
            }
            x11rb::connect(Some(&name)).ok()?;
            Some(true)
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
        PrivateDisplay::start_with(&[])
    }

    /// Gives the X server more arguments.
    pub fn start_with(more: &[&str]) -> PrivateDisplay {
        let folder = tempfile::tempdir().unwrap();
        let (name, server) = start_server(more);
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
        X11Desk::open(&self.name, self.folder.path().to_owned()).unwrap()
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

/// Runs steps in the window in front, with nobody asking to stop.
pub fn run(desk: &mut X11Desk, steps: &str) -> Result<Vec<Picture>, DeskStop> {
    let aim = desk.aim().unwrap();
    run_in(desk, &aim, steps)
}

pub fn run_in(desk: &mut X11Desk, aim: &Aim, steps: &str) -> Result<Vec<Picture>, DeskStop> {
    let steps: Vec<Step> = serde_json::from_str(steps).unwrap();
    desk.run(aim, &steps, &AtomicBool::new(false))
}

/// What reached a window. Times are the server's, in milliseconds.
#[derive(Clone, Debug, PartialEq)]
pub enum Reached {
    Key { name: String, text: char, time: u32 },
    KeyUp,
    Button { button: u8, x: i16, y: i16 },
}

pub struct TestWindow {
    pub connection: RustConnection,
    pub root: u32,
    pub id: u32,
    drawing: u32,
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
        let drawing = connection.generate_id().unwrap();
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
        connection
            .create_gc(drawing, id, &CreateGCAux::new())
            .unwrap();
        connection.map_window(id).unwrap();
        connection.sync().unwrap();

        TestWindow {
            connection,
            root,
            id,
            drawing,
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

    /// A window that lies on top without taking the focus, like a notification.
    pub fn open_above(display: &str, colour: u32, area: Rectangle) -> TestWindow {
        TestWindow::create(display, "Above", colour, area, true)
    }

    pub fn paint(&self, colour: u32) {
        let whole = Rectangle {
            x: 0,
            y: 0,
            width: 4000,
            height: 4000,
        };
        self.connection
            .change_gc(self.drawing, &ChangeGCAux::new().foreground(colour))
            .unwrap();
        self.connection
            .poly_fill_rectangle(self.id, self.drawing, &[whole])
            .unwrap();
        self.connection.sync().unwrap();
    }

    /// Everything that has reached this window since the last call.
    pub fn collect(&self) -> Vec<Reached> {
        self.connection.sync().unwrap();
        let setup = self.connection.setup();
        let count = setup.max_keycode - setup.min_keycode + 1;
        let mapping = self
            .connection
            .get_keyboard_mapping(setup.min_keycode, count)
            .unwrap()
            .reply()
            .unwrap();
        let mut reached = Vec::new();

        while let Some(event) = self.connection.poll_for_event().unwrap() {
            match event {
                Event::KeyPress(event) => {
                    let row = usize::from(event.detail - setup.min_keycode)
                        * usize::from(mapping.keysyms_per_keycode);
                    let shift = usize::from(event.state.contains(KeyButMask::SHIFT));
                    let altgr = 4 * usize::from(event.state.contains(KeyButMask::MOD5));
                    let keysym = xkeysym::Keysym::new(mapping.keysyms[row + shift + altgr]);
                    reached.push(Reached::Key {
                        name: keysym.name().unwrap_or_default().replace("XK_", ""),
                        text: keysym.key_char().unwrap_or('\0'),
                        time: event.time,
                    });
                }
                Event::KeyRelease(_) => reached.push(Reached::KeyUp),
                Event::ButtonPress(event) => reached.push(Reached::Button {
                    button: event.detail,
                    x: event.event_x,
                    y: event.event_y,
                }),
                _ => {}
            }
        }

        reached
    }

    /// The times at which `wanted` was pressed.
    pub fn times_of(&self, wanted: &str) -> Vec<u32> {
        let reached = self.collect();
        reached
            .into_iter()
            .filter_map(|event| match event {
                Reached::Key { name, time, .. } if name == wanted => Some(time),
                _ => None,
            })
            .collect()
    }

    /// Whether any key or button is down on this display.
    pub fn is_anything_held(&self) -> bool {
        let keys = self
            .connection
            .query_keymap()
            .unwrap()
            .reply()
            .unwrap()
            .keys;
        let state = self
            .connection
            .query_pointer(self.root)
            .unwrap()
            .reply()
            .unwrap()
            .mask;
        keys.iter().any(|held| *held != 0) || u16::from(state) & 0x1fff != 0
    }

    /// Acts like another program that presses keys or moves the mouse, or, with a device
    /// other than 0, like that keyboard itself.
    pub fn fake(&self, kind: u8, detail: u8, x: i16, y: i16, device: u8) {
        self.connection
            .xtest_fake_input(kind, detail, 0, self.root, x, y, device)
            .unwrap();
        self.connection.sync().unwrap();
    }

    /// The keyboard on the table, as far as an invisible display has one.
    pub fn open_keyboard(&self) -> RealKeyboard {
        let connection = &self.connection;
        let version = connection.xinput_xi_query_version(2, 2).unwrap();
        version.reply().unwrap();
        let devices = connection.xinput_xi_query_device(0u16).unwrap();
        let device = devices
            .reply()
            .unwrap()
            .infos
            .iter()
            .find(|device| device.name == b"Xvfb keyboard")
            .unwrap()
            .deviceid as u8;
        let opened = connection.xinput_open_device(device).unwrap();
        opened.reply().unwrap();
        let first_event = connection
            .extension_information(xinput::X11_EXTENSION_NAME)
            .unwrap()
            .unwrap()
            .first_event;
        RealKeyboard {
            device,
            first_event,
        }
    }

    pub fn keycode_of(&self, wanted: xkeysym::Keysym) -> u8 {
        let setup = self.connection.setup();
        let count = setup.max_keycode - setup.min_keycode + 1;
        let mapping = self
            .connection
            .get_keyboard_mapping(setup.min_keycode, count)
            .unwrap()
            .reply()
            .unwrap();
        let place = mapping
            .keysyms
            .iter()
            .position(|keysym| *keysym == wanted.raw())
            .unwrap();
        setup.min_keycode + (place / usize::from(mapping.keysyms_per_keycode)) as u8
    }
}

pub struct RealKeyboard {
    pub device: u8,
    first_event: u8,
}

impl RealKeyboard {
    pub fn press_and_release(&self, window: &TestWindow, key: u8) {
        for kind in [
            xinput::DEVICE_KEY_PRESS_EVENT,
            xinput::DEVICE_KEY_RELEASE_EVENT,
        ] {
            window.fake(self.first_event + kind, key, 0, 0, self.device);
        }
    }
}
