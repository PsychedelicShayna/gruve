//! What an ordinary window tells about itself.

mod private_display;

use gruve_desk::Desk;
use private_display::PrivateDisplay;

// Not in `terminals.rs`: a program that has started a terminal counts as one.
#[test]
fn an_ordinary_window_is_no_terminal() {
    let display = PrivateDisplay::start();
    let _window = display.open_window("Page", 0);

    let aim = display.desk().aim().unwrap();

    assert_eq!(aim.class, "Page");
    assert_eq!(aim.process, Some(std::process::id()));
    assert!(!aim.runs_terminal && !aim.asks_password);
}
