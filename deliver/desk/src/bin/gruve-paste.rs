//! Paste one dictation. Text never appears in argv or diagnostics.
use std::io::{self, Read};
use std::process::ExitCode;

use gruve_desk::paste;

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let (window, method, voice) = match args.as_slice() {
        [flag, window] if flag == "--pin" => {
            println!("{}", paste::pin_voice_target(window.parse()?)?);
            return Ok(());
        }
        [window, method] => (window, method, None),
        [flag, window, method, pin] if flag == "--voice" || flag == "--submit" => {
            (window, method, Some((pin, flag == "--submit")))
        }
        _ => return Err("invalid arguments".into()),
    };
    let window = window.parse()?;
    let mut text = Vec::new();
    io::stdin().read_to_end(&mut text)?;
    if text.is_empty() {
        return Err("empty text".into());
    }
    match voice {
        Some((pin, submit)) => paste::serve_voice(window, method, &text, pin, submit),
        None => paste::serve(window, method, &text),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}
