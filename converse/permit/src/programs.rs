//! Recognises programs by the names they give themselves: the class of their window and the
//! name of their process.
//!
//! The kernel cuts process names after 15 characters, and many programs exist in several
//! variants, so distinctive parts are compared where whole names would miss some.

use crate::Window;

/// Password managers, password prompts, login screens and lock screens.
const SECRET_PARTS: [&str; 22] = [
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
    // Prompts. Some are shortened so that they also match a name that was cut.
    "pinentry",
    "polkit",
    "policykit",
    "askpa",
    "openssh-as",
    "gcr-prompter",
    // Login and lock screens.
    "greeter",
    "screensav",
    "cinnamon-screen",
    "screenlocker",
];

const SECRET_NAMES: [&str; 12] = [
    "gksu",
    "gksudo",
    "kdesu",
    "kdesudo",
    "lxqt-sudo",
    "lxsudo",
    "lightdm-gtk-gre",
    "i3lock",
    "slock",
    "xlock",
    "xsecurelock",
    "light-locker",
];

/// "term" alone would be too short: Mattermost is no terminal.
const TERMINAL_PARTS: [&str; 17] = [
    "terminal",
    "terminator",
    "terminology",
    "termite",
    "xterm",
    "wezterm",
    "retro-term",
    "cosmic-term",
    "electerm",
    "termius",
    "waveterm",
    "mlterm",
    "rxvt",
    "konsole",
    "ghostty",
    "yakuake",
    "blackbox",
];

const TERMINAL_NAMES: [&str; 20] = [
    "alacritty",
    "aterm",
    "contour",
    "eterm",
    "guake",
    "hyper",
    "kgx",
    "kitty",
    "org.gnome.console",
    "org.gnome.ptyxis",
    "pterm",
    "ptyxis",
    "putty",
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
