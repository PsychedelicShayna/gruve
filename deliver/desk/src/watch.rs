//! Notices presses that this desk did not make.
//!
//! The X server reports every press together with the device it came from. Presses of our own
//! come from the server's built-in test device. So do those of programs like `xdotool`, which
//! count as the person's. Therefore each press of ours is announced before, and whatever was
//! not announced is somebody else's.

use std::collections::VecDeque;

use x11rb::connection::Connection;
use x11rb::errors::{ConnectionError, ReplyError};
use x11rb::protocol::Event;
use x11rb::protocol::xinput::{self, ConnectionExt, XIEventMask};
use x11rb::protocol::xproto::{Atom, ChangeWindowAttributesAux, ConnectionExt as _, EventMask};
use x11rb::rust_connection::RustConnection;

/// All pointers and keyboards that move the cursor or type into the focused window.
const ALL_MASTERS: u16 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pressed {
    Key(u8),
    Button(u8),
}

/// Listens until it is dropped. An idle listener would let reports pile up.
pub(crate) struct Watch<'a> {
    connection: &'a RustConnection,
    root: u32,
    /// The built-in devices that carry our own presses.
    test_devices: Vec<u16>,
    announced: VecDeque<Pressed>,
    somebody_pressed: bool,
    active_window: Option<Atom>,
    reading: bool,
}

fn listen(
    connection: &RustConnection,
    root: u32,
    mask: XIEventMask,
) -> Result<(), ConnectionError> {
    let events = xinput::EventMask {
        deviceid: ALL_MASTERS,
        mask: vec![mask],
    };
    connection.xinput_xi_select_events(root, &[events])?;
    connection.flush()
}

/// The built-in devices whose name starts with `name`.
pub(crate) fn find_devices(
    connection: &RustConnection,
    name: &str,
) -> Result<Vec<u16>, ReplyError> {
    let devices = connection.xinput_xi_query_device(0u16)?.reply()?;
    Ok(devices
        .infos
        .iter()
        .filter(|device| device.name.starts_with(name.as_bytes()))
        .map(|device| device.deviceid)
        .collect())
}

impl<'a> Watch<'a> {
    pub(crate) fn start(connection: &'a RustConnection, root: u32) -> Result<Self, ReplyError> {
        let test_devices = find_devices(connection, "Virtual core XTEST")?;
        // The last series may have ended before all its reports were read.
        while connection.poll_for_event()?.is_some() {}
        listen(
            connection,
            root,
            XIEventMask::RAW_KEY_PRESS | XIEventMask::RAW_BUTTON_PRESS,
        )?;

        Ok(Watch {
            connection,
            root,
            test_devices,
            announced: VecDeque::new(),
            somebody_pressed: false,
            active_window: None,
            reading: false,
        })
    }

    /// A voice paste uses a dedicated connection, dropped after the last key.
    /// Notice even a switch away and back while the application reads the text.
    pub(crate) fn guard_focus(&mut self, focus: u32, active: Atom) -> Result<(), ReplyError> {
        for (window, mask) in [
            (focus, EventMask::FOCUS_CHANGE | EventMask::STRUCTURE_NOTIFY),
            (self.root, EventMask::PROPERTY_CHANGE),
        ] {
            self.connection
                .change_window_attributes(
                    window,
                    &ChangeWindowAttributesAux::new().event_mask(mask),
                )?
                .check()?;
        }
        let events = xinput::EventMask {
            deviceid: ALL_MASTERS,
            mask: vec![
                XIEventMask::RAW_KEY_PRESS
                    | XIEventMask::RAW_BUTTON_PRESS
                    | XIEventMask::RAW_MOTION,
            ],
        };
        self.connection
            .xinput_xi_select_events(self.root, &[events])?
            .check()?;
        self.active_window = Some(active);
        Ok(())
    }

    /// Call this right before sending the press.
    pub(crate) fn announce(&mut self, pressed: Pressed) {
        self.announced.push_back(pressed);
    }

    /// Reading a long paste can involve scrolling. Keep watching focus,
    /// keys and clicks without receiving a stream of pointer motion.
    pub(crate) fn reading(&mut self) -> Result<(), ConnectionError> {
        listen(
            self.connection,
            self.root,
            XIEventMask::RAW_KEY_PRESS | XIEventMask::RAW_BUTTON_PRESS,
        )?;
        self.reading = true;
        Ok(())
    }

    /// Whether somebody else pressed anything since the start. The answer covers everything up
    /// to the last reply from the server.
    pub(crate) fn has_somebody_pressed(&mut self) -> Result<bool, ConnectionError> {
        while let Some(event) = self.connection.poll_for_event()? {
            if let Some(active) = self.active_window {
                match &event {
                    Event::FocusOut(_)
                    | Event::DestroyNotify(_)
                    | Event::UnmapNotify(_)
                    | Event::Error(_) => self.somebody_pressed = true,
                    Event::XinputRawMotion(_) if !self.reading => self.somebody_pressed = true,
                    Event::PropertyNotify(change) if change.atom == active => {
                        self.somebody_pressed = true
                    }
                    _ => {}
                }
            }
            let (pressed, device) = match event {
                Event::XinputRawKeyPress(event) => {
                    (Pressed::Key(event.detail as u8), event.sourceid)
                }
                Event::XinputRawButtonPress(event)
                    if self.reading && (4..=7).contains(&event.detail) =>
                {
                    continue;
                }
                Event::XinputRawButtonPress(event) => {
                    (Pressed::Button(event.detail as u8), event.sourceid)
                }
                _ => continue,
            };

            let is_ours =
                self.test_devices.contains(&device) && self.announced.front() == Some(&pressed);
            if is_ours {
                self.announced.pop_front();
            } else {
                self.somebody_pressed = true;
            }
        }

        Ok(self.somebody_pressed)
    }
}

impl Drop for Watch<'_> {
    fn drop(&mut self) {
        // This fails only if the connection is gone, and with it the reports.
        let _ = listen(self.connection, self.root, XIEventMask::default());
    }
}
