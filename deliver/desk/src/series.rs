//! Performs one planned series, and looks before every act whether it may go on.
//!
//! A key goes down and up again in one uninterrupted moment. Between two acts nothing is ever
//! held down, so there is nothing to release when a series ends early.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use x11rb::protocol::xproto::{
    ConnectionExt, GrabMode, GrabStatus, KEY_PRESS_EVENT, KEY_RELEASE_EVENT, KeyButMask,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

use crate::DeskStop;
use crate::aim::{Atoms, find_window_in_front};
use crate::capture::{Shot, capture};
use crate::keyboard::Chord;
use crate::plan::{Act, TimedAct};
use crate::server::HeldServer;
use crate::watch::{Pressed, Watch};

/// How often to look while waiting.
const BETWEEN_LOOKS: Duration = Duration::from_millis(5);

/// A desk that shakes moves the mouse a little. A hand moves it further.
const POINTER_SHAKES: i32 = 10;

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
    stop: &'a AtomicBool,
    watch: Watch<'a>,
    /// Where the pointer was at the start.
    pointer: (i16, i16),
    done: u16,
}

impl<'a> Series<'a> {
    pub(crate) fn start(
        connection: &'a RustConnection,
        root: u32,
        atoms: &'a Atoms,
        unseen: u32,
        window: u32,
        stop: &'a AtomicBool,
    ) -> Result<Self, DeskStop> {
        let watch = Watch::start(connection, root)?;
        let pointer = connection.query_pointer(root)?.reply()?;

        Ok(Series {
            connection,
            root,
            atoms,
            unseen,
            window,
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
        Ok(answer.status == GrabStatus::ALREADY_GRABBED)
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
    fn look(&mut self) -> Result<(), DeskStop> {
        let done = self.done;

        if self.stop.load(Ordering::Relaxed) {
            return Err(DeskStop::Stopped { done });
        }

        if self.has_person_acted()? {
            return Err(DeskStop::PersonActed { done });
        }

        let in_front = find_window_in_front(self.connection, self.root, self.atoms)?;
        let focused = self.connection.get_input_focus()?.reply()?.focus;
        if in_front != Some(self.window) || !self.is_inside(focused)? || self.is_keyboard_taken()? {
            return Err(DeskStop::FocusChanged { done });
        }

        Ok(())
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

    fn send(&self, kind: u8, detail: u8) -> Result<(), DeskStop> {
        self.connection
            .xtest_fake_input(kind, detail, x11rb::CURRENT_TIME, self.root, 0, 0, 0)?;
        Ok(())
    }

    fn press_keys(&mut self, chord: &Chord) -> Result<(), DeskStop> {
        let down = chord.modifiers.iter().chain([&chord.key]);
        for key in down.clone() {
            self.watch.announce(Pressed::Key(*key));
            self.send(KEY_PRESS_EVENT, *key)?;
        }
        for key in down.rev() {
            self.send(KEY_RELEASE_EVENT, *key)?;
        }
        Ok(())
    }

    fn perform(&mut self, act: &Act) -> Result<(), DeskStop> {
        match act {
            Act::Press(chord) => self.press_keys(chord)?,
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
            self.perform(&timed.act)?;
            drop(held);

            if timed.act == Act::Picture {
                let shot = capture(self.connection, self.root, self.window)?;
                last = shot.taken;
                shots.push(shot);
            }
        }

        Ok(shots)
    }
}
