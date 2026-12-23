//! Tries the crate from a terminal: prints every event until its input ends.

use std::io;

use gruve_media::Media;

fn main() -> io::Result<()> {
    let _media = Media::open(|event| println!("{event:?}"))?;
    for line in io::stdin().lines() {
        line?;
    }
    Ok(())
}
