//! Finds the physical keys for a key name or a character on the keyboard layout in use.

use x11rb::connection::Connection;
use x11rb::errors::ReplyError;
use x11rb::protocol::xinput::ConnectionExt as _;
use x11rb::protocol::xproto::{ConnectionExt, KeyButMask};
use x11rb::rust_connection::RustConnection;
use xkeysym::Keysym;

use crate::watch::find_devices;

/// The core keymap lists two layouts: levels 1 and 2 of each, then levels 3 and 4 of each.
const LEVELS_OF_LAYOUT: [[usize; 4]; 2] = [[0, 1, 4, 5], [2, 3, 6, 7]];

/// Keys that are pressed together. The modifiers go down first and come up last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Chord {
    pub(crate) modifiers: Vec<u8>,
    pub(crate) key: u8,
}

pub(crate) struct Keyboard {
    first_keycode: u8,
    /// Four levels per key: plain, Shift, AltGr, and both.
    keys: Vec<[Keysym; 4]>,
    pub(crate) caps_lock: bool,
}

fn find_levels(keysyms: &[u32], layout: usize) -> [Keysym; 4] {
    let level = |column: usize| Keysym::new(keysyms.get(column).copied().unwrap_or(0));
    let levels = LEVELS_OF_LAYOUT[layout].map(level);
    let is_blank = levels.iter().all(|keysym| *keysym == Keysym::NoSymbol);

    // Keys such as the arrows may be described in the first layout only.
    if is_blank {
        LEVELS_OF_LAYOUT[0].map(level)
    } else {
        levels
    }
}

/// Two keysyms have two names each. The library knows them by the older one.
fn older_name(name: &str) -> &str {
    match name {
        "Page_Up" => "Prior",
        "Page_Down" => "Next",
        other => other,
    }
}

impl Keyboard {
    /// Reads the layout of the built-in test device. The server switches to it with our first
    /// press, and it can differ from the layout of the keyboard on the table.
    ///
    /// Returns `None` if a third or fourth layout is active, which the core keymap leaves out.
    pub(crate) fn read(
        connection: &RustConnection,
        root: u32,
    ) -> Result<Option<Keyboard>, ReplyError> {
        let setup = connection.setup();
        let first_keycode = setup.min_keycode;
        let count = setup.max_keycode - first_keycode + 1;
        let device = find_devices(connection, "Virtual core XTEST keyboard")?;
        let device = device.first().copied().unwrap_or_default() as u8;
        let mapping = connection
            .xinput_get_device_key_mapping(device, first_keycode, count)?
            .reply()?;
        let state = connection.query_pointer(root)?.reply()?.mask;
        let layout = usize::from(u16::from(state) >> 13 & 0b11);

        if layout >= LEVELS_OF_LAYOUT.len() {
            return Ok(None);
        }

        let keys = mapping
            .keysyms
            .chunks(usize::from(mapping.keysyms_per_keycode).max(1))
            .map(|keysyms| find_levels(keysyms, layout))
            .collect();

        Ok(Some(Keyboard {
            first_keycode,
            keys,
            caps_lock: state.contains(KeyButMask::LOCK),
        }))
    }

    /// The key that carries a keysym, and the level it is on. Lower levels win.
    fn find(&self, is_wanted: impl Fn(Keysym) -> bool) -> Option<(u8, usize)> {
        (0..4).find_map(|level| {
            let index = self
                .keys
                .iter()
                .position(|levels| is_wanted(levels[level]))?;
            Some((self.first_keycode + index as u8, level))
        })
    }

    fn find_by_name(&self, name: &str) -> Option<(u8, usize)> {
        let name = older_name(name);
        self.find(|keysym| keysym.name().and_then(|full| full.strip_prefix("XK_")) == Some(name))
    }

    fn build_chord(&self, held: &[&str], (key, level): (u8, usize)) -> Option<Chord> {
        let needs_shift = level % 2 == 1;
        let needs_altgr = level >= 2;
        let mut modifiers: Vec<u8> = Vec::new();

        let needed = held
            .iter()
            .copied()
            .chain(needs_shift.then_some("Shift_L"))
            .chain(needs_altgr.then_some("ISO_Level3_Shift"));

        for name in needed {
            let (modifier, _) = self.find_by_name(name)?;
            if !modifiers.contains(&modifier) {
                modifiers.push(modifier);
            }
        }

        Some(Chord { modifiers, key })
    }

    /// The keys that type `character`.
    pub(crate) fn chord_for_character(&self, character: char) -> Option<Chord> {
        let place =
            self.find(|keysym| !keysym.is_keypad_key() && keysym.key_char() == Some(character))?;
        self.build_chord(&[], place)
    }

    /// The keys for a name such as `Left`, `a`, `?` or `ctrl+l`.
    pub(crate) fn chord_for_name(&self, name: &str) -> Option<Chord> {
        let mut only_character = name.chars();
        if let (Some(character), None) = (only_character.next(), only_character.next()) {
            return self.chord_for_character(character);
        }

        let mut parts: Vec<&str> = name.split('+').collect();
        let key = parts.pop()?;
        let held: Vec<&str> = parts
            .into_iter()
            .map(|modifier| match modifier {
                "ctrl" => Some("Control_L"),
                "shift" => Some("Shift_L"),
                "alt" => Some("Alt_L"),
                "super" => Some("Super_L"),
                _ => None,
            })
            .collect::<Option<_>>()?;

        self.build_chord(&held, self.find_by_name(key)?)
    }
}
