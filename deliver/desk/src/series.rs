//! Performs one planned series, and looks before every act whether it may go on.
//!
//! A key goes down and up again in one uninterrupted moment. Between two acts nothing is ever
//! held down, so there is nothing to release when a series ends early.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use x11rb::protocol::xproto::{
    BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, ConnectionExt, GrabMode, GrabStatus, KEY_PRESS_EVENT,
    KEY_RELEASE_EVENT, KeyButMask, MOTION_NOTIFY_EVENT,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

use crate::DeskStop;
use crate::aim::{Atoms, find_area, find_process, find_window_in_front};
use crate::capture::{Shot, capture};
use crate::keyboard::Chord;
use crate::plan::{Act, TimedAct};
use crate::server::HeldServer;
use crate::watch::{Pressed, Watch};

/// How often to look while waiting.
const BETWEEN_LOOKS: Duration = Duration::from_millis(5);

/// A desk that shakes moves the mouse a little. A hand moves it further.
const POINTER_SHAKES: i32 = 10;

/// Window managers may hold back a click until they have handled it themselves.
const LONGEST_CLICK: Duration = Duration::from_millis(500);

const WHEEL_UP: u8 = 4;
const WHEEL_DOWN: u8 = 5;

/// Held or locked, these change what our keys mean.
const MODIFIERS: [KeyButMask; 4] = [
    KeyButMask::SHIFT,
    KeyButMask::CONTROL,
    KeyButMask::MOD1,
    KeyButMask::MOD4,
];

const BUTTONS: [KeyButMask; 5] = [
    KeyButMask::BUTTON1,
    KeyButMask::BUTTON2,
    KeyButMask::BUTTON3,
    KeyButMask::BUTTON4,
    KeyButMask::BUTTON5,
];

fn has_any(state: KeyButMask, wanted: &[KeyButMask]) -> bool {
    wanted.iter().any(|one| state.contains(*one))
}

pub(crate) struct Series<'a> {
    connection: &'a RustConnection,
    root: u32,
    atoms: &'a Atoms,
    /// A window that is never shown, for asking who holds keyboard and mouse.
    unseen: u32,
    window: u32,
    /// Who owned the window when it was aimed at.
    process: Option<u32>,
    stop: &'a AtomicBool,
    watch: Watch<'a>,
    /// Where the pointer was at the start, or where this series put it.
    pointer: (i16, i16),
    done: u16,
}

impl<'a> Series<'a> {
    pub(crate) fn start(
        connection: &'a RustConnection,
        root: u32,
        atoms: &'a Atoms,
        unseen: u32,
        target: (u32, Option<u32>),
        stop: &'a AtomicBool,
    ) -> Result<Self, DeskStop> {
        let watch = Watch::start(connection, root)?;
        let pointer = connection.query_pointer(root)?.reply()?;

        Ok(Series {
            connection,
            root,
            atoms,
            unseen,
            window: target.0,
            process: target.1,
            stop,
            watch,
            pointer: (pointer.root_x, pointer.root_y),
            done: 0,
        })
    }

    /// Whether `window` is the aimed window or lies inside it.
    fn is_inside(&self, mut window: u32) -> Result<bool, DeskStop> {
        // 0 and 1 are not windows: nothing has the focus, or whatever is under the pointer.
        while window > 1 && window != self.root {
            if window == self.window {
                return Ok(true);
            }
            window = self.connection.query_tree(window)?.reply()?.parent;
        }
        Ok(false)
    }

    /// Whether some program keeps all keys for itself. Asking for the keyboard with a window
    /// that is not shown never succeeds, so this changes nothing. The answer tells the reason:
    /// somebody else has it, or only our window is unsuitable.
    fn is_keyboard_taken(&self) -> Result<bool, DeskStop> {
        let answer = self
            .connection
            .grab_keyboard(
                false,
                self.unseen,
                x11rb::CURRENT_TIME,
                GrabMode::ASYNC,
                GrabMode::ASYNC,
            )?
            .reply()?;
        Ok(answer.status != GrabStatus::NOT_VIEWABLE)
    }

    /// The same for the mouse. Whoever has it can also hold back all keys, and let them go
    /// when another window is in front.
    fn is_pointer_taken(&self) -> Result<bool, DeskStop> {
        let answer = self
            .connection
            .grab_pointer(
                false,
                self.unseen,
                x11rb::protocol::xproto::EventMask::NO_EVENT,
                GrabMode::ASYNC,
                GrabMode::ASYNC,
                x11rb::NONE,
                x11rb::NONE,
                x11rb::CURRENT_TIME,
            )?
            .reply()?;
        Ok(answer.status != GrabStatus::NOT_VIEWABLE)
    }

    /// The number of a closed window is used again, perhaps for a program nobody asked about.
    fn is_same_program(&self) -> bool {
        find_process(self.connection, self.window).is_ok_and(|process| process == self.process)
    }

    fn has_person_acted(&mut self) -> Result<bool, DeskStop> {
        let keys = self.connection.query_keymap()?.reply()?.keys;
        let pointer = self.connection.query_pointer(self.root)?.reply()?;
        let moved = (i32::from(pointer.root_x) - i32::from(self.pointer.0))
            .abs()
            .max((i32::from(pointer.root_y) - i32::from(self.pointer.1)).abs());

        Ok(self.watch.has_somebody_pressed()?
            || keys.iter().any(|held| *held != 0)
            || has_any(pointer.mask, &MODIFIERS)
            || has_any(pointer.mask, &BUTTONS)
            || moved > POINTER_SHAKES)
    }

    /// Checks everything that ends a series early.
    pub(crate) fn look(&mut self) -> Result<(), DeskStop> {
        let done = self.done;

        if self.has_person_acted()? {
            return Err(DeskStop::PersonActed { done });
        }

        let in_front = find_window_in_front(self.connection, self.root, self.atoms)?;
        let focused = self.connection.get_input_focus()?.reply()?.focus;
        if in_front != Some(self.window)
            || !self.is_same_program()
            || !self.is_inside(focused)?
            || self.is_keyboard_taken()?
            || self.is_pointer_taken()?
        {
            return Err(DeskStop::FocusChanged { done });
        }

        self.look_once_more()
    }

    pub(crate) fn guard_focus(&mut self, focus: u32) -> Result<(), DeskStop> {
        self.watch
            .guard_focus(focus, self.atoms._NET_ACTIVE_WINDOW)?;
        Ok(())
    }

    pub(crate) fn reading(&mut self) -> Result<(), DeskStop> {
        self.watch.reading()?;
        Ok(())
    }

    pub(crate) fn still_reading(&mut self) -> Result<(), DeskStop> {
        self.look_once_more()
    }

    pub(crate) fn finish_reading(&mut self) -> Result<(), DeskStop> {
        // A passive pointer move during review is fine. All the guards
        // for a key press, including the exact field, still apply.
        let pointer = self.connection.query_pointer(self.root)?.reply()?;
        self.pointer = (pointer.root_x, pointer.root_y);
        self.look()
    }

    /// Whether the person or the stop flag came in while the server answered other questions.
    /// This one asks it nothing, so it can be the very last thing before a press.
    fn look_once_more(&mut self) -> Result<(), DeskStop> {
        let done = self.done;
        if self.watch.has_somebody_pressed()? {
            return Err(DeskStop::PersonActed { done });
        }
        if self.stop.load(Ordering::Relaxed) {
            return Err(DeskStop::Stopped { done });
        }
        Ok(())
    }

    fn refuse_place(&self, why: &str) -> DeskStop {
        DeskStop::Refused(format!("after {} presses, {why}", self.done))
    }

    fn wait_until(&mut self, due: Instant) -> Result<(), DeskStop> {
        loop {
            let left = due.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            self.look()?;
            std::thread::sleep(left.min(BETWEEN_LOOKS));
        }
    }

    fn send(&self, kind: u8, detail: u8, x: i16, y: i16) -> Result<(), DeskStop> {
        self.connection
            .xtest_fake_input(kind, detail, x11rb::CURRENT_TIME, self.root, x, y, 0)?;
        Ok(())
    }

    /// Queue releases before checking any press. An error after a press is
    /// ambiguous, so callers must never retry this chord.
    pub(crate) fn press_keys(&mut self, chord: &Chord, checked: bool) -> Result<(), DeskStop> {
        let down = chord.modifiers.iter().chain([&chord.key]);
        let mut requests = Vec::new();
        let mut send = |kind, key| -> Result<(), DeskStop> {
            let request = self
                .connection
                .xtest_fake_input(kind, key, 0, self.root, 0, 0, 0)?;
            if checked {
                requests.push(request);
            }
            Ok(())
        };
        for key in down.clone() {
            self.watch.announce(Pressed::Key(*key));
            send(KEY_PRESS_EVENT, *key)?;
        }
        for key in down.rev() {
            send(KEY_RELEASE_EVENT, *key)?;
        }
        for request in requests {
            request.check()?;
        }
        Ok(())
    }

    fn press_button(&mut self, button: u8) -> Result<(), DeskStop> {
        self.look_once_more()?;
        self.watch.announce(Pressed::Button(button));
        self.send(BUTTON_PRESS_EVENT, button, 0, 0)?;
        self.send(BUTTON_RELEASE_EVENT, button, 0, 0)
    }

    /// Whether a click at this point of the screen would reach the aimed window.
    fn is_on_top_at(&self, x: i16, y: i16) -> Result<bool, DeskStop> {
        let mut current = self.root;

        while current != self.window {
            let below = self
                .connection
                .translate_coordinates(self.root, current, x, y)?
                .reply()?
                .child;
            if below == x11rb::NONE {
                return Ok(false);
            }
            current = below;
        }

        Ok(true)
    }

    fn move_pointer(&mut self, x: i16, y: i16) -> Result<(), DeskStop> {
        if !self.is_on_top_at(x, y)? {
            return Err(self.refuse_place("something else lies over that place in the window"));
        }
        self.send(MOTION_NOTIFY_EVENT, 0, x, y)?;

        // The server keeps the pointer on the screen, where another window may be.
        let pointer = self.connection.query_pointer(self.root)?.reply()?;
        self.pointer = (pointer.root_x, pointer.root_y);
        if !pointer.same_screen || self.pointer != (x, y) {
            return Err(
                self.refuse_place("the mouse pointer cannot get to that place in the window")
            );
        }
        Ok(())
    }

    fn click(&mut self, x: i16, y: i16, button: u8) -> Result<(), DeskStop> {
        let area = find_area(self.connection, self.root, self.window)?;
        let is_inside = (0..area.width as i32).contains(&i32::from(x))
            && (0..area.height as i32).contains(&i32::from(y));
        let place = (
            i16::try_from(area.x + i32::from(x)),
            i16::try_from(area.y + i32::from(y)),
        );

        let (true, (Ok(x), Ok(y))) = (is_inside, place) else {
            return Err(self.refuse_place(&format!("{x}, {y} is outside the window")));
        };
        self.move_pointer(x, y)?;
        self.press_button(button)
    }

    /// The wheel acts on the window under the pointer, so the pointer has to be there first.
    fn scroll(&mut self, down: bool) -> Result<(), DeskStop> {
        // The pointer may have been shaken over the edge since the start. A server can also have
        // several screens with the same coordinates, and our moves do not lead from one to another.
        let pointer = self.connection.query_pointer(self.root)?.reply()?;
        if !pointer.same_screen || !self.is_on_top_at(pointer.root_x, pointer.root_y)? {
            let area = find_area(self.connection, self.root, self.window)?;
            let middle = (
                area.x + area.width as i32 / 2,
                area.y + area.height as i32 / 2,
            );
            self.move_pointer(middle.0 as i16, middle.1 as i16)?;
        }
        self.press_button(if down { WHEEL_DOWN } else { WHEEL_UP })
    }

    /// Waits until the release of our own button has taken effect. Until then it would look
    /// as if the person held it.
    fn wait_for_release(&mut self) -> Result<(), DeskStop> {
        let start = Instant::now();
        while start.elapsed() < LONGEST_CLICK {
            let state = self.connection.query_pointer(self.root)?.reply()?.mask;
            if !has_any(state, &BUTTONS) {
                return Ok(());
            }
            self.look_once_more()?;
            std::thread::sleep(Duration::from_millis(1));
        }
        Err(DeskStop::Failed(format!(
            "after {} presses, another program held back the release of the mouse button",
            self.done
        )))
    }

    fn perform(&mut self, act: &Act) -> Result<(), DeskStop> {
        match act {
            Act::Press(chord) => self.press_keys(chord, false)?,
            Act::Click { x, y, button } => self.click(*x, *y, *button)?,
            Act::Scroll { down } => self.scroll(*down)?,
            Act::Picture | Act::Nothing => return Ok(()),
        }
        self.done += 1;
        Ok(())
    }

    /// Performs the plan and returns the pictures it asks for.
    pub(crate) fn perform_all(mut self, plan: &[TimedAct]) -> Result<Vec<Shot>, DeskStop> {
        let mut shots = Vec::new();
        let mut last = Instant::now();

        for timed in plan {
            self.wait_until(last + timed.after)?;

            let held = HeldServer::hold(self.connection)?;
            self.look()?;
            last = Instant::now();
            if timed.act == Act::Picture {
                shots.push(capture(self.connection, self.root, self.window, held)?);
            } else {
                self.perform(&timed.act)?;
                drop(held);
            }

            if matches!(timed.act, Act::Click { .. } | Act::Scroll { .. }) {
                self.wait_for_release()?;
            }
        }

        // Any answer from the server means that it has dealt with the last press.
        self.connection.get_input_focus()?.reply()?;
        Ok(shots)
    }
}
