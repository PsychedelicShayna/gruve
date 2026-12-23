//! Performs steps in the window in front of a display, and says what happened.
//!
//! ```sh
//! cargo run --example series -- :97 /tmp/pictures '[{"do":"key","key":"Left","times":3,"gap_ms":250}]'
//! ```

use std::env;
use std::sync::atomic::AtomicBool;

use gruve_desk::{Desk, X11Desk};
use gruve_events::Step;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let [display, folder, steps] = &arguments[..] else {
        return Err("usage: series <display> <folder for pictures> <steps as JSON>".into());
    };
    let steps: Vec<Step> = serde_json::from_str(steps)?;

    let mut desk = X11Desk::open(display, folder.into())?;
    let aim = desk.aim().ok_or("no window is in front")?;
    println!("{aim:#?}");

    for picture in desk.run(&aim, &steps, &AtomicBool::new(false))? {
        let size = picture.jpeg.len() / 1000;
        println!(
            "{} (complete: {}, for the model: {size} kB)",
            picture.png.display(),
            picture.complete
        );
    }
    Ok(())
}
