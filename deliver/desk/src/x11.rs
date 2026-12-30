//! The desk on an X11 display.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use gruve_events::Step;
use x11rb::connection::Connection;
use x11rb::protocol::composite::ConnectionExt as _;
use x11rb::protocol::xinput::ConnectionExt as _;
use x11rb::protocol::xproto::{ConnectionExt, CreateWindowAux, WindowClass};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

use crate::aim::{self, Atoms};
use crate::keyboard::Keyboard;
use crate::plan::{self, TimedAct};
use crate::series::Series;
use crate::{Aim, Desk, DeskStop, Picture, encode};

pub struct X11Desk {
    connection: RustConnection,
    root: u32,
    atoms: Atoms,
    unseen: u32,
    pictures: PathBuf,
}

pub(crate) fn create_unseen_window(connection: &RustConnection, root: u32) -> Result<u32, DeskStop> {
    let window = connection.generate_id()?;
    connection
        .create_window(
            0,
            window,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &CreateWindowAux::new(),
        )?
        .check()?;
    Ok(window)
}

/// The address of a display on this machine, such as `:5` or `:5.0`. The library reads other
/// forms differently: it takes the path of any socket for display 0.
pub(crate) fn find_address(display: &str) -> Option<String> {
    let numbers = display.strip_prefix(':')?;
    let (number, screen) = numbers.split_once('.').unwrap_or((numbers, "0"));
    let is_number = |text: &str| !text.is_empty() && text.bytes().all(|one| one.is_ascii_digit());

    (is_number(number) && is_number(screen)).then(|| format!("unix/{display}"))
}

impl X11Desk {
    /// The X server's process ID for a window, whether or not it still has focus.
    pub fn owner(display: &str, window: u32) -> Result<Option<u32>, DeskStop> {
        let address = find_address(display)
            .ok_or_else(|| DeskStop::Refused("expected a local X11 display".to_owned()))?;
        let (connection, _) = x11rb::connect(Some(&address))?;
        connection.get_window_attributes(window)?.reply()?;
        Ok(aim::find_process(&connection, window)?)
    }

    /// Connects to `display`, for example `:0`. Pictures go into the folder `pictures`, which
    /// is created if it is missing.
    pub fn open(display: &str, pictures: PathBuf) -> Result<X11Desk, DeskStop> {
        let address = find_address(display).ok_or_else(|| {
            DeskStop::Refused("a display has to be given as a number, like :5".to_owned())
        })?;
        std::fs::create_dir_all(&pictures)?;

        let (connection, screen) = x11rb::connect(Some(&address))?;
        let root = connection.setup().roots[screen].root;

        // The server wants to know which versions we speak. All of these are over ten years old.
        connection.xinput_xi_query_version(2, 2)?.reply()?;
        connection.xtest_get_version(2, 2)?.reply()?;
        connection.composite_query_version(0, 4)?.reply()?;

        let atoms = Atoms::new(&connection)?.reply()?;
        let unseen = create_unseen_window(&connection, root)?;

        Ok(X11Desk {
            connection,
            root,
            atoms,
            unseen,
            pictures,
        })
    }

    fn plan(&self, steps: &[Step]) -> Result<Vec<TimedAct>, DeskStop> {
        let keyboard = Keyboard::read(&self.connection, self.root)?.ok_or_else(|| {
            DeskStop::Refused("a third or fourth keyboard layout is active".to_owned())
        })?;
        plan::plan(steps, &keyboard)
    }
}

impl Desk for X11Desk {
    fn aim(&self) -> Option<Aim> {
        // An error here means that the window has just closed, so it is not in front either.
        aim::describe_window_in_front(&self.connection, self.root, &self.atoms)
            .ok()
            .flatten()
    }

    fn check(&self, steps: &[Step]) -> Result<(), DeskStop> {
        self.plan(steps).map(drop)
    }

    fn run(
        &mut self,
        aim: &Aim,
        steps: &[Step],
        stop: &AtomicBool,
    ) -> Result<Vec<Picture>, DeskStop> {
        let plan = self.plan(steps)?;
        let series = Series::start(
            &self.connection,
            self.root,
            &self.atoms,
            self.unseen,
            (aim.window, aim.process),
            stop,
        )?;
        let shots = series.perform_all(&plan)?;

        // Encoding takes long, so it waits until the last key is pressed.
        encode::save_all(&shots, &self.pictures)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_display_is_a_number_and_nothing_else() {
        assert_eq!(find_address(":97").as_deref(), Some("unix/:97"));
        assert_eq!(find_address(":97.1").as_deref(), Some("unix/:97.1"));

        for other in [
            "",
            ":",
            "97",
            "/tmp/.X11-unix/X97",
            "unix:/tmp/.X11-unix/X97",
            "localhost:97",
            ":97.",
            ":97/:0",
        ] {
            assert_eq!(find_address(other), None, "{other}");
        }
    }
}
