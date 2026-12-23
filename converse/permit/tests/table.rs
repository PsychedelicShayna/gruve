//! Each table lists steps in one kind of window, and the permission they need.

use gruve_events::{
    Class::{self, Confirm, Free, Named, Never},
    Step,
};
use gruve_permit::{Focus, Window, classify, settle};

const BROWSER: Window = Window {
    class: "firefox",
    program: "firefox",
    runs_terminal: false,
    focus: Focus::Unknown,
};

fn key(name: &str) -> Step {
    Step::Key {
        key: name.to_owned(),
        times: 1,
        gap_ms: 50,
    }
}

fn text(text: &str) -> Step {
    Step::Text {
        text: text.to_owned(),
    }
}

fn click(button: u8) -> Step {
    Step::Click { x: 1, y: 1, button }
}

/// One step of every kind, among them the most harmless ones.
fn one_of_each() -> [Step; 7] {
    [
        Step::Wait { ms: 1 },
        Step::Picture,
        Step::Scroll { lines: 1 },
        key("Left"),
        key("Return"),
        text("hello"),
        click(1),
    ]
}

fn check(window: &Window, table: &[(Step, Class)]) {
    for (step, class) in table {
        assert_eq!(classify(step, window), *class, "{step:?} in {window:?}");
    }
}

#[test]
fn looking_around_in_a_browser_is_free() {
    check(
        &BROWSER,
        &[
            (key("Left"), Free),
            (key("Down"), Free),
            (key("space"), Free),
            (key("Page_Down"), Free),
            (key("Next"), Free),
            (key("Home"), Free),
            (key("End"), Free),
            (Step::Scroll { lines: -5 }, Free),
            (Step::Wait { ms: 250 }, Free),
            (Step::Picture, Free),
        ],
    );
}

#[test]
fn typing_clicking_and_known_shortcuts_must_be_asked_for() {
    check(
        &BROWSER,
        &[
            (key("a"), Named),
            (key("?"), Named),
            (key("é"), Named),
            (key("ctrl+l"), Named),
            (key("alt+Left"), Named),
            (text("a harmless sentence"), Named),
            (click(1), Named),
            (click(3), Named),
        ],
    );
}

#[test]
fn whatever_may_send_delete_or_close_is_confirmed() {
    check(
        &BROWSER,
        &[
            (key("Return"), Confirm),
            (key("KP_Enter"), Confirm),
            (key("ctrl+Return"), Confirm),
            (key("Delete"), Confirm),
            (key("BackSpace"), Confirm),
            (key("ctrl+w"), Confirm),
            (key("alt+F4"), Confirm),
            (key("ctrl+v"), Confirm),
            (key("ctrl+minus"), Confirm),
            (key("Escape"), Confirm),
            (click(2), Confirm),
            (text("sent at once\n"), Confirm),
            (text("next\tfield"), Confirm),
        ],
    );
}

#[test]
fn unknown_steps_are_confirmed() {
    check(
        &BROWSER,
        &[
            (key(""), Confirm),
            (key("left"), Confirm),
            (key("super+shift+q"), Confirm),
            (key("ctrl+alt+F1"), Confirm),
            (key("Left, which is harmless"), Confirm),
            (key("\n"), Confirm),
            (click(0), Confirm),
            (click(4), Confirm),
        ],
    );
}

#[test]
fn return_is_lighter_only_in_a_known_address_bar() {
    let address_bar = Window {
        focus: Focus::AddressBar,
        ..BROWSER
    };
    let text_field = Window {
        focus: Focus::TextField,
        ..BROWSER
    };

    let twice = Step::Key {
        key: "Return".to_owned(),
        times: 2,
        gap_ms: 50,
    };

    check(&address_bar, &[(key("Return"), Named), (twice, Confirm)]);
    check(&text_field, &[(key("Return"), Confirm)]);
}

#[test]
fn space_and_arrows_write_in_a_text_field() {
    for focus in [Focus::TextField, Focus::AddressBar] {
        let window = Window { focus, ..BROWSER };
        check(
            &window,
            &[
                (key("space"), Named),
                (key("Left"), Named),
                (key("Page_Down"), Free),
                (Step::Picture, Free),
            ],
        );
    }
}

#[test]
fn everything_in_a_terminal_is_confirmed() {
    let known_by_class = [
        "XTerm",
        "kitty",
        "Alacritty",
        "org.wezfurlong.wezterm",
        "Gnome-terminal",
        "konsole",
        "com.mitchellh.ghostty",
        "st-256color",
        "org.kde.yakuake",
        "PuTTY",
        "pterm",
        "Eterm",
        "mlterm",
        "Termius",
    ];
    let terminals = known_by_class.map(|class| Window { class, ..BROWSER });
    let known_by_process = Window {
        class: "renamed",
        program: "gnome-terminal-",
        ..BROWSER
    };
    let editor_with_shell = Window {
        class: "Code",
        program: "code",
        runs_terminal: true,
        ..BROWSER
    };

    for window in terminals
        .iter()
        .chain([&known_by_process, &editor_with_shell])
    {
        for step in one_of_each() {
            check(window, &[(step, Confirm)]);
        }
    }
}

#[test]
fn a_chat_program_is_no_terminal() {
    let mattermost = Window {
        class: "Mattermost",
        program: "mattermost-desk",
        ..BROWSER
    };

    check(
        &mattermost,
        &[(Step::Picture, Free), (text("hello"), Named)],
    );
}

#[test]
fn a_window_without_any_name_is_confirmed() {
    let nameless = Window {
        class: "",
        program: "",
        ..BROWSER
    };

    for step in one_of_each() {
        check(&nameless, &[(step, Confirm)]);
    }
}

#[test]
fn nothing_is_allowed_near_a_password() {
    let classes = [
        // Password managers.
        "KeePassXC",
        "Bitwarden",
        "1Password",
        "org.gnome.seahorse.Application",
        // Login prompts.
        "Pinentry-gtk-2",
        "Polkit-gnome-authentication-agent-1",
        "ssh-askpass",
        "lightdm-gtk-greeter",
        // Lock screens.
        "i3lock",
        "XScreenSaver",
    ];
    // The kernel cuts these names after 15 characters.
    let processes = [
        "keepassxc",
        "polkit-gnome-au",
        "lxqt-policykit-",
        "gnome-ssh-askpa",
        "lxqt-openssh-as",
        "gcr-prompter",
        "lxqt-sudo",
        "sddm-greeter-qt",
        "lightdm-gtk-gre",
        "xfce4-screensav",
        "cinnamon-screen",
        "kscreenlocker_g",
    ];
    let password_field = Window {
        focus: Focus::Password,
        ..BROWSER
    };
    let sudo_in_terminal = Window {
        class: "XTerm",
        program: "xterm",
        runs_terminal: true,
        focus: Focus::Password,
    };
    let guarded_by_class = classes.map(|class| Window { class, ..BROWSER });
    let guarded_by_process = processes.map(|program| Window {
        class: "renamed",
        program,
        ..BROWSER
    });

    for window in guarded_by_class
        .iter()
        .chain(&guarded_by_process)
        .chain([&password_field, &sudo_in_terminal])
    {
        for step in one_of_each() {
            check(window, &[(step, Never)]);
        }
    }
}

#[test]
fn the_judge_can_only_settle_what_the_person_may_have_named() {
    assert_eq!(settle(Named, Some(0.90)), Free);
    assert_eq!(settle(Named, Some(1.0)), Free);
    assert_eq!(settle(Named, Some(0.89)), Confirm);
    assert_eq!(settle(Named, Some(f32::NAN)), Confirm);
    assert_eq!(settle(Named, Some(90.0)), Confirm);
    assert_eq!(settle(Named, None), Confirm);

    for class in [Free, Confirm, Never] {
        assert_eq!(settle(class, Some(1.0)), class);
        assert_eq!(settle(class, None), class);
    }
}
