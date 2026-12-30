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

mod voice;
pub use voice::{pin_voice_target, serve_review, serve_voice};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// T3 has a separate accelerator for pasting a large recording inline.
/// Normal text (including a question's reply box) uses ordinary Paste.
/// Choose once before the shortcut. A clipboard read cannot tell us
/// whether retrying in the application would duplicate the message.
fn paste_keys(method: &str, bytes: usize, pid: u32) -> Result<&'static str> {
    let t3 = std::fs::read_link(format!("/proc/{pid}/exe"))
        .is_ok_and(|file| file.file_name().is_some_and(|name| name == "t3code"));
    match method {
        "ctrl-v" => Ok("ctrl+v"),
        "ctrl-shift-v" if t3 && bytes < 32768 => Ok("ctrl+v"),
        "ctrl-shift-v" => Ok("ctrl+shift+v"),
        _ => Err("unknown input method".into()),
    }
}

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

struct Clipboard<'a> {
    c: RustConnection,
    root: u32,
    wm: aim::Atoms,
    atoms: ClipAtoms,
    window: u32,
    pid: u32,
    owner: u32,
    text: &'a [u8],
}

impl<'a> Clipboard<'a> {
    fn new(window: u32, text: &'a [u8]) -> Result<Self> {
        let (c, screen) = x11rb::connect(None)?;
        let root = c.setup().roots[screen].root;
        let wm = aim::Atoms::new(&c)?.reply()?;
        let atoms = ClipAtoms::new(&c)?.reply()?;
        if window == NONE
            || aim::find_window_in_front(&c, root, &wm)? != Some(window)
            || text.len() + 64 > c.maximum_request_bytes()
        {
            return Err("paste target or size changed".into());
        }
        let pid = aim::find_process(&c, window)?.ok_or("missing target process")?;
        let owner = x11::create_unseen_window(&c, root)?;
        Ok(Self {
            c,
            root,
            wm,
            atoms,
            window,
            pid,
            owner,
            text,
        })
    }

    fn active(&self) -> Result<bool> {
        Ok(aim::find_window_in_front(&self.c, self.root, &self.wm)? == Some(self.window))
    }

    fn claim(&self) -> Result<()> {
        self.c
            .set_selection_owner(self.owner, self.atoms.CLIPBOARD, CURRENT_TIME)?
            .check()?;
        if !self.owns(&self.c)? || !self.active()? {
            return Err("lost the clipboard or window".into());
        }
        Ok(())
    }

    fn owns(&self, c: &RustConnection) -> Result<bool> {
        Ok(c.get_selection_owner(self.atoms.CLIPBOARD)?.reply()?.owner == self.owner)
    }

    fn requested(&self, r: &SelectionRequestEvent) -> bool {
        r.selection == self.atoms.CLIPBOARD && r.owner == self.owner
    }

    fn formats(&self) -> [Atom; 4] {
        let a = &self.atoms;
        [a.UTF8_STRING, a.TEXT_UTF8, a.TEXT_PLAIN, a.TEXT]
    }

    /// Only a successful text transfer returns a property. TARGETS and
    /// unsupported formats say nothing about a paste.
    fn transfer(&self, r: &SelectionRequestEvent, allow_text: bool) -> Result<Option<Atom>> {
        let property = if r.property == NONE {
            r.target
        } else {
            r.property
        };
        if r.target == self.atoms.TARGETS {
            let mut targets = self.formats().to_vec();
            targets.push(self.atoms.TARGETS);
            self.c
                .change_property32(
                    PropMode::REPLACE,
                    r.requestor,
                    property,
                    AtomEnum::ATOM,
                    &targets,
                )?
                .check()?;
            notify(&self.c, r, property)?;
        } else if allow_text && self.formats().contains(&r.target) {
            let kind = if r.target == self.atoms.TEXT {
                self.atoms.UTF8_STRING
            } else {
                r.target
            };
            self.c
                .change_property8(PropMode::REPLACE, r.requestor, property, kind, self.text)?
                .check()?;
            notify(&self.c, r, property)?;
            return Ok(Some(property));
        } else {
            notify(&self.c, r, NONE)?;
        }
        Ok(None)
    }

    // A clipboard manager can destroy a request window at any time. A
    // failed request never proves transfer and must not cost us ownership.
    fn serve(&self, mut delivered: bool) -> Result<()> {
        loop {
            match self.c.wait_for_event()? {
                Event::SelectionClear(_) => return Ok(()),
                Event::SelectionRequest(r) if self.requested(&r) => {
                    let allow = delivered
                        || (aim::find_process(&self.c, r.requestor).ok().flatten()
                            == Some(self.pid)
                            && self.active()?);
                    if self.transfer(&r, allow).ok().flatten().is_some() && !delivered {
                        delivered = true;
                        writeln!(io::stdout(), "received")?;
                        io::stdout().flush()?;
                    }
                }
                _ => {}
            }
        }
    }
}

/// Keep serving the selection until it is replaced. The calling controller
/// bounds the wait for the first receipt and owns the helper's lifetime.
pub fn serve(window: u32, method: &str, text: &[u8]) -> Result<()> {
    let clipboard = Clipboard::new(window, text)?;
    let keys = paste_keys(method, text.len(), clipboard.pid)?;
    clipboard.claim()?;
    if !Command::new("xdotool")
        .args(["key", "--clearmodifiers", keys])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()?
        .success()
    {
        return Err("could not send the paste shortcut".into());
    }
    clipboard.serve(false)
}
