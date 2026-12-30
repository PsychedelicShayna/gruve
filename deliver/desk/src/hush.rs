//! One passive X11 shortcut, valid only for the lifetime of the voice
//! owner. No new input devices and no changes to the window manager.
use x11rb::connection::Connection;
use x11rb::protocol::{
    Event,
    xproto::{ConnectionExt, GrabMode, ModMask},
};
use x11rb::rust_connection::RustConnection;
use xkeysym::Keysym;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub struct HushKey {
    connection: RustConnection,
    key: u8,
}

impl HushKey {
    pub fn register(display: &str) -> Result<Self> {
        let (connection, screen) = x11rb::connect(Some(display))?;
        let setup = connection.setup();
        let root = setup.roots[screen].root;
        let first = setup.min_keycode;
        let mapping = connection
            .get_keyboard_mapping(first, setup.max_keycode - first + 1)?
            .reply()?;
        let index = mapping
            .keysyms
            .chunks(usize::from(mapping.keysyms_per_keycode).max(1))
            .position(|keys| keys.first().copied().map(Keysym::new) == Some(Keysym::End))
            .ok_or("No dedicated End key")?;
        let key = first + index as u8;
        // Never replace an existing grab. If any one is taken, dropping
        // the connection releases the entire partial set.
        for lock in [
            ModMask::default(),
            ModMask::LOCK,
            ModMask::M2,
            ModMask::LOCK | ModMask::M2,
        ] {
            connection
                .grab_key(
                    false,
                    root,
                    ModMask::M4 | lock,
                    key,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                )?
                .check()?;
        }
        Ok(Self { connection, key })
    }

    pub fn listen(self, mut hush: impl FnMut() -> bool) {
        let mut last: Option<u32> = None;
        while let Ok(event) = self.connection.wait_for_event() {
            if let Event::KeyPress(e) = event
                && e.detail == self.key
            {
                let repeated = last.is_some_and(|t| e.time.wrapping_sub(t) < 350);
                last = Some(e.time);
                if !repeated && !hush() {
                    return;
                }
            }
        }
    }
}
