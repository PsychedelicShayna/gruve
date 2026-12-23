//! Describes the window in front.

use std::fs;

use x11rb::errors::ReplyError;
use x11rb::properties::WmClass;
use x11rb::protocol::res::{ClientIdMask, ClientIdSpec, ConnectionExt as _};
use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt};
use x11rb::rust_connection::RustConnection;

use crate::foreign::make_one_short_line;
use crate::terminal;
use crate::{Aim, Area};

x11rb::atom_manager! {
    pub(crate) Atoms: AtomsCookie {
        _NET_ACTIVE_WINDOW,
        _NET_WM_NAME,
        UTF8_STRING,
    }
}

/// The window that the window manager calls active.
pub(crate) fn find_window_in_front(
    connection: &RustConnection,
    root: u32,
    atoms: &Atoms,
) -> Result<Option<u32>, ReplyError> {
    let active = connection
        .get_property(
            false,
            root,
            atoms._NET_ACTIVE_WINDOW,
            AtomEnum::WINDOW,
            0,
            1,
        )?
        .reply()?;
    Ok(active
        .value32()
        .and_then(|mut windows| windows.next())
        .filter(|window| *window != 0))
}

pub(crate) fn find_area(
    connection: &RustConnection,
    root: u32,
    window: u32,
) -> Result<Area, ReplyError> {
    let size = connection.get_geometry(window)?.reply()?;
    let corner = connection
        .translate_coordinates(window, root, 0, 0)?
        .reply()?;
    Ok(Area {
        x: i32::from(corner.dst_x),
        y: i32::from(corner.dst_y),
        width: u32::from(size.width),
        height: u32::from(size.height),
    })
}

/// The owner as the server knows it. What a window says about itself may be wrong, and inside
/// a sandbox it usually is.
pub(crate) fn find_process(
    connection: &RustConnection,
    window: u32,
) -> Result<Option<u32>, ReplyError> {
    let wanted = ClientIdSpec {
        client: window,
        mask: ClientIdMask::LOCAL_CLIENT_PID,
    };
    let owners = connection.res_query_client_ids(&[wanted])?.reply()?;
    Ok(owners
        .ids
        .first()
        .and_then(|owner| owner.value.first().copied()))
}

fn read_text(
    connection: &RustConnection,
    window: u32,
    name: Atom,
    kind: Atom,
) -> Result<String, ReplyError> {
    let property = connection
        .get_property(false, window, name, kind, 0, 1024)?
        .reply()?;
    Ok(String::from_utf8_lossy(&property.value).into_owned())
}

fn find_title(
    connection: &RustConnection,
    window: u32,
    atoms: &Atoms,
) -> Result<String, ReplyError> {
    let title = read_text(connection, window, atoms._NET_WM_NAME, atoms.UTF8_STRING)?;
    if !title.is_empty() {
        return Ok(title);
    }
    read_text(
        connection,
        window,
        AtomEnum::WM_NAME.into(),
        AtomEnum::ANY.into(),
    )
}

pub(crate) fn describe_window_in_front(
    connection: &RustConnection,
    root: u32,
    atoms: &Atoms,
) -> Result<Option<Aim>, ReplyError> {
    let Some(window) = find_window_in_front(connection, root, atoms)? else {
        return Ok(None);
    };

    let class = WmClass::get(connection, window)?.reply_unchecked()?;
    let process = find_process(connection, window)?;
    let program =
        process.and_then(|process| fs::read_to_string(format!("/proc/{process}/comm")).ok());
    let terminal = terminal::look_into(process);

    Ok(Some(Aim {
        window,
        process,
        program: make_one_short_line(&program.unwrap_or_default()),
        class: class
            .map(|class| make_one_short_line(&String::from_utf8_lossy(class.class())))
            .unwrap_or_default(),
        title: make_one_short_line(&find_title(connection, window, atoms)?),
        area: find_area(connection, root, window)?,
        runs_terminal: terminal.is_running,
        asks_password: terminal.asks_password,
    }))
}
