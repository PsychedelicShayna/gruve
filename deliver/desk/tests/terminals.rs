//! Recognising a terminal, and a password prompt in it, without knowing its name.

mod private_display;

use std::process::{Child, Command};

use gruve_desk::{Aim, Desk, DeskStop};
use private_display::{PrivateDisplay, run_in, wait_for};

/// Opens a terminal under a name that gives nothing away.
fn open_terminal(display: &PrivateDisplay, script: &str) -> Child {
    Command::new("xterm")
        .args(["-class", "Notes", "-e", "sh", "-c", script])
        .env("DISPLAY", &display.name)
        .spawn()
        .expect("the tests need xterm")
}

fn wait_for_aim(display: &PrivateDisplay, is_wanted: impl Fn(&Aim) -> bool) -> Aim {
    let desk = display.desk();
    wait_for("such a window", || desk.aim().filter(&is_wanted))
}

#[test]
fn a_shell_inside_gives_a_terminal_away() {
    let display = PrivateDisplay::start();
    let mut terminal = open_terminal(&display, "cat");

    let aim = wait_for_aim(&display, |aim| aim.runs_terminal);

    assert_eq!(aim.class, "Notes");
    assert_eq!(aim.process, Some(terminal.id()));
    assert!(!aim.asks_password);
    terminal.kill().unwrap();
    terminal.wait().unwrap();
}

#[test]
fn a_hidden_line_is_taken_for_a_password() {
    let display = PrivateDisplay::start();
    let mut terminal = open_terminal(&display, "stty -echo; echo Password:; read -r answer");

    wait_for_aim(&display, |aim| aim.runs_terminal && aim.asks_password);

    terminal.kill().unwrap();
    terminal.wait().unwrap();
}

#[test]
fn a_new_program_does_not_inherit_the_aim_with_the_number_of_a_closed_window() {
    let display = PrivateDisplay::start();
    let mut desk = display.desk();
    let mut old = open_terminal(&display, "cat");
    let aim = wait_for("the first window", || desk.aim());
    old.kill().unwrap();
    old.wait().unwrap();
    wait_for("an empty screen", || desk.aim().is_none().then_some(()));

    let mut new = open_terminal(&display, "cat");
    let again = wait_for("the second window", || desk.aim());
    assert_eq!(again.window, aim.window);

    let stop = run_in(&mut desk, &aim, r#"[{"do":"key","key":"Left"}]"#).unwrap_err();

    assert_eq!(stop, DeskStop::FocusChanged { done: 0 });
    new.kill().unwrap();
    new.wait().unwrap();
}
