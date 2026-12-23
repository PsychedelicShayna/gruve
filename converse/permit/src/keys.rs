//! Which keys are known, by the X11 names that a step uses. A key that is not listed here is
//! unknown, and an unknown key needs the person's word.

/// They move the view or the cursor, or pause a video.
const MOVING: [&str; 11] = [
    "Left",
    "Right",
    "Up",
    "Down",
    "space",
    "Home",
    "End",
    "Page_Up",
    "Page_Down",
    "Prior",
    "Next",
];

/// Shortcuts that look around: find, go back, change the tab or the zoom. Shortcuts that send,
/// close, delete, save or paste are left out on purpose.
const LOOKING_AROUND: [&str; 22] = [
    "Tab",
    "shift+Tab",
    "Escape",
    "F11",
    "alt+Left",
    "alt+Right",
    "ctrl+Home",
    "ctrl+End",
    "ctrl+Tab",
    "ctrl+shift+Tab",
    "ctrl+Page_Up",
    "ctrl+Page_Down",
    "ctrl+a",
    "ctrl+c",
    "ctrl+f",
    "ctrl+l",
    "ctrl+t",
    "ctrl+0",
    "ctrl+plus",
    "ctrl+minus",
    "shift+space",
    "shift+slash",
];

pub(crate) fn is_moving(key: &str) -> bool {
    MOVING.contains(&key)
}

/// In a text field these change or replace what is written there.
pub(crate) fn is_arrow_or_space(key: &str) -> bool {
    matches!(key, "Left" | "Right" | "Up" | "Down" | "space")
}

/// A single character, or a shortcut that only looks around.
pub(crate) fn is_ordinary(key: &str) -> bool {
    let mut characters = key.chars();
    let is_character = matches!(
        (characters.next(), characters.next()),
        (Some(character), None) if !character.is_control()
    );
    is_character || LOOKING_AROUND.contains(&key)
}
