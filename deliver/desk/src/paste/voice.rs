//! Voice-only protocol. Keep the clipboard and keyboard on separate X connections:
//! draining raw input between presses must never consume a selection request.
use std::io::{self, Write};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xinput::ConnectionExt as _;
use x11rb::protocol::xproto::{
    ChangeWindowAttributesAux, ConnectionExt, EventMask, KeyButMask, Property,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

use super::{Clipboard, Result};
use crate::keyboard::{Chord, Keyboard};
use crate::series::Series;
use crate::server::HeldServer;
use crate::{aim, x11};

// Give the target a chance to dispatch its paste after consuming the property.
// This is additional settling time, never a substitute for the receipt.
const SETTLE: Duration = Duration::from_millis(100);
const TIMEOUT: Duration = Duration::from_secs(3);

fn local_display() -> Result<String> {
    let display = std::env::var("DISPLAY")?;
    if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty()) {
        return Err("voice input needs X11".into());
    }
    x11::find_address(&display).ok_or_else(|| "voice input needs a local display".into())
}

struct Target {
    pid: u32,
    focus: u32,
    focus_pid: u32,
    token: String,
}

enum Receipt {
    Read,
    InterruptedAfterRead,
}

fn target(c: &RustConnection, root: u32, wm: &aim::Atoms, window: u32) -> Result<Target> {
    if window <= 1 || window == root || aim::find_window_in_front(c, root, wm)? != Some(window) {
        return Err("inactive window".into());
    }
    let focus = c.get_input_focus()?.reply()?.focus;
    let mut child = focus;
    while child != window {
        if child <= 1 || child == root {
            return Err("focus outside window".into());
        }
        child = c.query_tree(child)?.reply()?.parent;
    }
    let pid = aim::find_process(c, window)?
        .filter(|p| *p > 0)
        .ok_or("unknown owner")?;
    let focus_pid = if focus == window {
        pid
    } else {
        aim::find_process(c, focus)?
            .filter(|p| *p > 0)
            .ok_or("unknown focus owner")?
    };
    let token = format!(
        "v1/{window}/{pid}/{focus}/{focus_pid}/{root}/{}",
        local_display()?
    );
    Ok(Target {
        pid,
        focus,
        focus_pid,
        token,
    })
}

/// Called at the start of recording. Do not retain window titles or contents.
pub fn pin_voice_target(window: u32) -> Result<String> {
    let (c, screen) = x11rb::connect(Some(&local_display()?))?;
    let root = c.setup().roots[screen].root;
    let wm = aim::Atoms::new(&c)?.reply()?;
    let _held = HeldServer::hold(&c)?;
    Ok(target(&c, root, &wm, window)?.token)
}

fn chord(c: &RustConnection, root: u32, name: &str) -> Result<Chord> {
    let mask = c.query_pointer(root)?.reply()?.mask;
    if mask.intersects(KeyButMask::MOD3 | KeyButMask::MOD5) {
        return Err("unexpected modifier".into());
    }
    let chord = Keyboard::read(c, root)?
        .and_then(|keyboard| keyboard.chord_for_name(name))
        .ok_or("unknown key")?;
    if chord.modifiers.len() != name.matches('+').count() {
        return Err("unexpected chord".into());
    }
    Ok(chord)
}

impl Clipboard<'_> {
    /// Some clients (including Chromium) request text on an invisible window.
    /// Match its server-reported PID, then require that exact window to consume
    /// the text property. A format query or another client's read cannot count.
    fn wait_for_read(
        &self,
        series: &mut Series<'_>,
        pinned: &Target,
        deadline: Instant,
        submit: bool,
    ) -> Result<Receipt> {
        let mut pending = None;
        let mut written = false;
        let mut settled = None;
        loop {
            if Instant::now() >= deadline {
                if settled.is_some() {
                    return Ok(Receipt::InterruptedAfterRead);
                }
                return Err("no paste receipt".into());
            }
            let Some(event) = self.c.poll_for_event()? else {
                if settled.is_some_and(|due| Instant::now() >= due) {
                    return Ok(Receipt::Read);
                }
                std::thread::sleep(Duration::from_millis(3));
                continue;
            };
            match event {
                Event::SelectionClear(_) if settled.is_some() => {
                    return Ok(Receipt::InterruptedAfterRead);
                }
                Event::SelectionClear(_) => return Err("clipboard replaced".into()),
                Event::SelectionRequest(r) if self.requested(&r) && r.response_type & 0x80 == 0 => {
                    if !self.formats().contains(&r.target) {
                        let _ = self.transfer(&r, false);
                        continue;
                    }
                    if series.look().is_err() {
                        if settled.is_some() {
                            return Ok(Receipt::InterruptedAfterRead);
                        }
                        return Err("interrupted paste".into());
                    }
                    let _held = HeldServer::hold(&self.c)?;
                    if !self.owns(&self.c)?
                        || target(&self.c, self.root, &self.wm, self.window)?.token != pinned.token
                    {
                        return Err("target changed".into());
                    }
                    let pid = aim::find_process(&self.c, r.requestor).ok().flatten();
                    if pid != Some(pinned.pid) && pid != Some(pinned.focus_pid) {
                        let _ = self.transfer(&r, false);
                        continue;
                    }
                    if pending.is_some() {
                        return Err("overlapping text requests".into());
                    }
                    self.c
                        .change_window_attributes(
                            r.requestor,
                            &ChangeWindowAttributesAux::new()
                                .event_mask(EventMask::PROPERTY_CHANGE),
                        )?
                        .check()?;
                    if let Some(property) = self.transfer(&r, true)? {
                        pending = Some((r.requestor, property));
                        written = false;
                        settled = None;
                    }
                }
                Event::PropertyNotify(p)
                    if pending == Some((p.window, p.atom)) && p.response_type & 0x80 == 0 =>
                {
                    // Require the matching write followed directly by deletion.
                    // Overwriting the property (even with TARGETS) voids it.
                    if !written && p.state == Property::NEW_VALUE {
                        written = true;
                        continue;
                    }
                    if !written || p.state != Property::DELETE {
                        return Err("paste property changed".into());
                    }
                    let _ = self
                        .c
                        .change_window_attributes(
                            p.window,
                            &ChangeWindowAttributesAux::new().event_mask(EventMask::NO_EVENT),
                        )?
                        .check();
                    if !submit {
                        return Ok(Receipt::Read);
                    }
                    // A client can fetch more than one representation. Keep
                    // answering while it does so, then settle after its last read.
                    pending = None;
                    settled = Some(Instant::now() + SETTLE);
                }
                _ => {}
            }
        }
    }

    fn deliver_voice(&self, keys: &str, pin: &str, submit: bool) -> Result<&'static str> {
        let (c, _) = x11rb::connect(Some(&local_display()?))?;
        c.xinput_xi_query_version(2, 2)?.reply()?;
        c.xtest_get_version(2, 2)?.reply()?;
        let unseen = x11::create_unseen_window(&c, self.root)?;
        let pinned = target(&c, self.root, &self.wm, self.window)?;
        if pinned.token != pin || pinned.pid != self.pid {
            return Err("stale target".into());
        }
        let stop = AtomicBool::new(false);
        let mut series = Series::start(
            &c,
            self.root,
            &self.wm,
            unseen,
            (self.window, Some(self.pid)),
            &stop,
        )?;
        series.guard_focus(pinned.focus)?;
        series.look()?;
        self.claim()?;
        let deadline = Instant::now() + TIMEOUT;
        let check = |series: &mut Series<'_>, name: &str| -> Result<Chord> {
            let keys = chord(&c, self.root, name)?;
            if !self.owns(&c)? || target(&c, self.root, &self.wm, self.window)?.token != pin {
                return Err("target or clipboard changed".into());
            }
            series.look()?;
            if Instant::now() >= deadline {
                return Err("expired paste".into());
            }
            Ok(keys)
        };
        {
            let _held = HeldServer::hold(&c)?;
            let paste = check(&mut series, keys)?;
            series.press_keys(&paste, true)?;
        }
        if let Receipt::InterruptedAfterRead =
            self.wait_for_read(&mut series, &pinned, deadline, submit)?
        {
            return Ok("withheld");
        }
        if !submit {
            return Ok("pasted");
        }
        let _held = HeldServer::hold(&c)?;
        let Ok(enter) = check(&mut series, "Return") else {
            return Ok("withheld");
        };
        series.press_keys(&enter, true)?;
        Ok("submitted")
    }
}

/// Exactly one response. Later clipboard requests can never trigger a key.
pub fn serve_voice(window: u32, method: &str, text: &[u8], pin: &str, submit: bool) -> Result<()> {
    let keys = match method {
        "ctrl-v" => "ctrl+v",
        "ctrl-shift-v" => "ctrl+shift+v",
        _ => return Err("unsupported voice input method".into()),
    };
    local_display()?;
    if std::str::from_utf8(text)?.trim().is_empty() || text.contains(&0) {
        return Err("invalid voice text".into());
    }
    let clipboard = Clipboard::new(window, text)?;
    let outcome = clipboard.deliver_voice(keys, pin, submit)?;
    writeln!(io::stdout(), "{outcome}")?;
    io::stdout().flush()?;
    if clipboard.owns(&clipboard.c)? {
        clipboard.serve(true)?;
    }
    Ok(())
}
