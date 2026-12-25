//! Notes the window in front of a display, waits, and then does the steps in it.
//!
//! ```sh
//! cargo run --example steps -- :97 /tmp/pictures 1000 '[{"do":"key","key":"Left","times":3}]'
//! ```

use std::env;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::thread::sleep;
use std::time::Duration;

use gruve_desk::{Desk, X11Desk};
use gruve_events::{Step, UttId, WorkerId};
use gruve_steps::Hands;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let [display, folder, wait_ms, steps] = &arguments[..] else {
        return Err("usage: steps <display> <folder for pictures> <ms to wait> <steps>".into());
    };
    let steps: Vec<Step> = serde_json::from_str(steps)?;
    let wait = Duration::from_millis(wait_ms.parse()?);

    let (display, folder) = (display.clone(), PathBuf::from(folder));
    let open = move || {
        let desk = X11Desk::open(&display, folder.clone())?;
        Ok(Box::new(desk) as Box<dyn Desk>)
    };
    let (sender, ends) = channel();
    let mut hands = Hands::new(Arc::new(open), move |ended| {
        let _ = sender.send(ended);
    });

    hands.note_window(UttId(1));
    sleep(wait);
    hands.begin(WorkerId(1), &[UttId(1)], steps);
    let ended = ends.recv()?;
    println!("{:?}: {}", ended.outcome, ended.report);
    for picture in ended.pictures {
        println!("{}", picture.png.display());
    }
    Ok(())
}
