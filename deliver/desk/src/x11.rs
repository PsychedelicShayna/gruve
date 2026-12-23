//! The desk on an X11 display.

use x11rb::connection::Connection;
use x11rb::rust_connection::RustConnection;

use crate::aim::{self, Atoms};
use crate::{Aim, Desk, DeskStop};

pub struct X11Desk {
    connection: RustConnection,
    root: u32,
    atoms: Atoms,
}

impl X11Desk {
    /// Connects to `display`, for example `:0`.
    pub fn open(display: &str) -> Result<X11Desk, DeskStop> {
        let (connection, screen) = x11rb::connect(Some(display))?;
        let root = connection.setup().roots[screen].root;

        let atoms = Atoms::new(&connection)?.reply()?;

        Ok(X11Desk {
            connection,
            root,
            atoms,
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
}
