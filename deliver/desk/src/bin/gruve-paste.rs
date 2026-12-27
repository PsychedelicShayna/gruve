//! Paste one dictation. Text never appears in argv or diagnostics.
use std::io::{self, Read};
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(window) = args.next().and_then(|id| id.parse().ok()) else {
        return ExitCode::FAILURE;
    };
    let Some(method) = args.next() else {
        return ExitCode::FAILURE;
    };
    let mut text = Vec::new();
    if io::stdin().read_to_end(&mut text).is_err() || text.is_empty() {
        return ExitCode::FAILURE;
    }
    match gruve_desk::paste::serve(window, &method, &text) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}
