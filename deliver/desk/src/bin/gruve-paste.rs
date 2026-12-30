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
        [flag, window, method, pin, length] if flag == "--review" => {
            // Read just the paste. Keep stdin as a private one-use control
            // pipe, so no other invocation can press Enter for this paste.
            let length = length.parse::<usize>()?;
            if !(1..=16 * 1024 * 1024).contains(&length) {
                return Err("invalid paste size".into());
            }
            let mut bytes = vec![0; length];
            io::stdin().read_exact(&mut bytes)?;
            return paste::serve_review(window.parse()?, method, &bytes, pin);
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
