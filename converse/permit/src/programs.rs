//! Recognises programs by the names they give themselves: the class of their window and the
//! name of their process.
//!
//! The kernel cuts process names after 15 characters, and many programs exist in several
//! variants, so distinctive parts are compared where whole names would miss some.

use crate::Window;

/// Password managers, password prompts and lock screens.
const SECRET_PARTS: [&str; 20] = [
    // Password managers.
    "keepass",
    "bitwarden",
    "1password",
    "enpass",
    "lastpass",
    "dashlane",
    "proton-pass",
    "proton pass",
    "qtpass",
    "seahorse",
    "kwallet",
    "world.secrets",
    // Prompts.
    "pinentry",
    "polkit",
    "policykit",
    "askpass",
    "gcr-prompter",
    "sddm-greeter",
    // Lock screens.
    "screensaver",
    "screenlocker",
];

const SECRET_NAMES: [&str; 12] = [
    "gksu",
    "gksudo",
    "kdesu",
    "kdesudo",
    "lxqt-sudo",
    "lxsudo",
    "i3lock",
    "slock",
    "xlock",
    "xsecurelock",
    "swaylock",
    "light-locker",
];

/// Most terminals carry "term" in their name. A program that only happens to do so costs one
/// needless question.
const TERMINAL_PARTS: [&str; 4] = ["term", "konsole", "ghostty", "rxvt"];

const TERMINAL_NAMES: [&str; 18] = [
    "alacritty",
    "contour",
    "foot",
    "footclient",
    "guake",
    "hyper",
    "kgx",
    "kitty",
    "org.gnome.console",
    "org.gnome.ptyxis",
    "ptyxis",
    "rio",
    "sakura",
    "st",
    "st-256color",
    "tabby",
    "tilda",
    "tilix",
];

fn is_any_of(window: &Window, parts: &[&str], names: &[&str]) -> bool {
    [window.class, window.program].into_iter().any(|name| {
        let name = name.to_lowercase();
        names.contains(&name.as_str()) || parts.iter().any(|part| name.contains(part))
    })
}

pub(crate) fn guards_secrets(window: &Window) -> bool {
    is_any_of(window, &SECRET_PARTS, &SECRET_NAMES)
}

pub(crate) fn is_terminal(window: &Window) -> bool {
    is_any_of(window, &TERMINAL_PARTS, &TERMINAL_NAMES)
}
