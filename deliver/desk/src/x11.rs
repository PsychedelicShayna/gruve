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
use crate::series::Series;
use crate::{Aim, Desk, DeskStop, Picture, encode, plan};

pub struct X11Desk {
    connection: RustConnection,
    root: u32,
    atoms: Atoms,
    unseen: u32,
    pictures: PathBuf,
}

fn create_unseen_window(connection: &RustConnection, root: u32) -> Result<u32, DeskStop> {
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

impl X11Desk {
    /// Connects to `display`, for example `:0`. Pictures go into the folder `pictures`.
    pub fn open(display: &str, pictures: PathBuf) -> Result<X11Desk, DeskStop> {
        let (connection, screen) = x11rb::connect(Some(display))?;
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
}

impl Desk for X11Desk {
    fn aim(&self) -> Option<Aim> {
        // An error here means that the window has just closed, so it is not in front either.
        aim::describe_window_in_front(&self.connection, self.root, &self.atoms)
            .ok()
            .flatten()
    }

    fn run(
        &mut self,
        aim: &Aim,
        steps: &[Step],
        stop: &AtomicBool,
    ) -> Result<Vec<Picture>, DeskStop> {
        let keyboard = Keyboard::read(&self.connection, self.root)?.ok_or_else(|| {
            DeskStop::Refused("a third or fourth keyboard layout is active".to_owned())
        })?;
        let plan = plan::plan(steps, &keyboard)?;
        let series = Series::start(
            &self.connection,
            self.root,
            &self.atoms,
            self.unseen,
            aim.window,
            stop,
        )?;
        let shots = series.perform_all(&plan)?;

        // Encoding takes long, so it waits until the last key is pressed.
        shots
            .iter()
            .map(|shot| Ok(encode::save(shot, &self.pictures)?))
            .collect()
    }
}
