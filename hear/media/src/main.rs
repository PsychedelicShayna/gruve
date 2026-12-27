//! Tries the crate from a terminal: prints every event, and takes `pause` and `resume`.

use std::io;
use std::sync::{Arc, atomic::AtomicBool};

use gruve_events::Effect;
use gruve_media::Media;

fn main() -> io::Result<()> {
    let print = |event| println!("{event:?}");
    let media = match std::env::args().nth(1).as_deref() {
        Some("--check-silence") => Media::for_wake(print, Arc::new(AtomicBool::new(true)))?,
        None => Media::open(print)?,
        _ => return Err(io::Error::other("usage: gruve-media [--check-silence]")),
    };

    for line in io::stdin().lines() {
        match line?.trim() {
            "pause" => media.carry_out(&Effect::PauseMedia),
            "resume" => media.carry_out(&Effect::ResumeMedia),
            _ => eprintln!("Type pause or resume. End with Ctrl+D."),
        }
    }
    Ok(())
}
