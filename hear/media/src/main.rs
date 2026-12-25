//! Tries the crate from a terminal: prints every event, and takes `pause` and `resume`.

use std::io;

use gruve_events::Effect;
use gruve_media::Media;

fn main() -> io::Result<()> {
    let media = Media::open(|event| println!("{event:?}"))?;

    for line in io::stdin().lines() {
        match line?.trim() {
            "pause" => media.carry_out(&Effect::PauseMedia),
            "resume" => media.carry_out(&Effect::ResumeMedia),
            _ => eprintln!("Type pause or resume. End with Ctrl+D."),
        }
    }
    Ok(())
}
