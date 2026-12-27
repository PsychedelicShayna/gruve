//! A new clipboard must not overtake a pending paste. Acknowledge after the
//! intended X11 application requests text and the server accepts the transfer.
//! TARGETS queries and requests from unrelated clipboard monitors do not count.
use std::io::{self, Write};
use std::process::{Command, Stdio};

use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ConnectionExt, EventMask, PropMode, SELECTION_NOTIFY_EVENT,
    SelectionNotifyEvent, SelectionRequestEvent,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{CURRENT_TIME, NONE};

use crate::{aim, x11};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

x11rb::atom_manager! {
    ClipAtoms: ClipAtomsCookie {
        CLIPBOARD, TARGETS, UTF8_STRING, TEXT,
        TEXT_PLAIN: b"text/plain",
        TEXT_UTF8: b"text/plain;charset=utf-8",
    }
}

fn notify(c: &RustConnection, r: &SelectionRequestEvent, property: Atom) -> Result<()> {
    let message = SelectionNotifyEvent {
        response_type: SELECTION_NOTIFY_EVENT,
        sequence: 0,
        time: r.time,
        requestor: r.requestor,
        selection: r.selection,
        target: r.target,
        property,
    };
    c.send_event(false, r.requestor, EventMask::NO_EVENT, message)?
        .check()?;
    Ok(())
}

/// Keep serving the selection until it is replaced. The calling controller
/// bounds the wait for the first receipt and owns the helper's lifetime.
pub fn serve(window: u32, method: &str, text: &[u8]) -> Result<()> {
    let keys = match method {
        "ctrl-v" => "ctrl+v",
        "ctrl-shift-v" => "ctrl+shift+v",
        _ => return Err("unknown input method".into()),
    };
    let (c, screen) = x11rb::connect(None)?;
    let root = c.setup().roots[screen].root;
    let wm = aim::Atoms::new(&c)?.reply()?;
    let atoms = ClipAtoms::new(&c)?.reply()?;
    let active = || {
        Ok::<_, Box<dyn std::error::Error>>(
            aim::find_window_in_front(&c, root, &wm)? == Some(window),
        )
    };
    if window == NONE || !active()? || text.len() + 64 > c.maximum_request_bytes() {
        return Err("paste target or size changed".into());
    }
    let pid = aim::find_process(&c, window)?.ok_or("missing target process")?;
    let owner = x11::create_unseen_window(&c, root)?;
    let formats = [
        atoms.UTF8_STRING,
        atoms.TEXT_UTF8,
        atoms.TEXT_PLAIN,
        atoms.TEXT,
    ];
    c.set_selection_owner(owner, atoms.CLIPBOARD, CURRENT_TIME)?
        .check()?;
    if c.get_selection_owner(atoms.CLIPBOARD)?.reply()?.owner != owner || !active()? {
        return Err("lost the clipboard or window".into());
    }
    if !Command::new("xdotool")
        .args(["key", "--clearmodifiers", keys])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()?
        .success()
    {
        return Err("could not send the paste shortcut".into());
    }

    // A clipboard manager can destroy a request window at any time. A
    // failed request never proves transfer and must not cost us ownership.
    let transfer = |r: SelectionRequestEvent, delivered: bool| -> Result<bool> {
        let property = if r.property == NONE {
            r.target
        } else {
            r.property
        };
        if r.target == atoms.TARGETS {
            let mut targets = formats.to_vec();
            targets.push(atoms.TARGETS);
            c.change_property32(
                PropMode::REPLACE,
                r.requestor,
                property,
                AtomEnum::ATOM,
                &targets,
            )?
            .check()?;
            notify(&c, &r, property)?;
        } else if formats.contains(&r.target)
            && (delivered || aim::find_process(&c, r.requestor)? == Some(pid) && active()?)
        {
            let kind = if r.target == atoms.TEXT {
                atoms.UTF8_STRING
            } else {
                r.target
            };
            c.change_property8(PropMode::REPLACE, r.requestor, property, kind, text)?
                .check()?;
            notify(&c, &r, property)?;
            return Ok(true);
        } else {
            notify(&c, &r, NONE)?;
        }
        Ok(false)
    };
    let mut delivered = false;
    loop {
        match c.wait_for_event()? {
            Event::SelectionClear(_) => return Ok(()),
            Event::SelectionRequest(r) if r.selection == atoms.CLIPBOARD && r.owner == owner => {
                if transfer(r, delivered).unwrap_or(false) && !delivered {
                    delivered = true;
                    writeln!(io::stdout(), "received")?;
                    io::stdout().flush()?;
                }
            }
            _ => {}
        }
    }
}
