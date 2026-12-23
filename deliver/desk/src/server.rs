//! Holds the X server for a moment, so that nothing can change between a check and the press
//! that relies on it. Other programs wait meanwhile, so keep it short.

use x11rb::connection::Connection;
use x11rb::errors::ConnectionError;
use x11rb::protocol::xproto::ConnectionExt;
use x11rb::rust_connection::RustConnection;

/// Lets go when dropped.
pub(crate) struct HeldServer<'a> {
    connection: &'a RustConnection,
}

impl<'a> HeldServer<'a> {
    pub(crate) fn hold(connection: &'a RustConnection) -> Result<Self, ConnectionError> {
        connection.grab_server()?;
        Ok(HeldServer { connection })
    }
}

impl Drop for HeldServer<'_> {
    fn drop(&mut self) {
        // This fails only if the connection is gone, and then the server lets go by itself.
        let _ = self.connection.ungrab_server();
        let _ = self.connection.flush();
    }
}
