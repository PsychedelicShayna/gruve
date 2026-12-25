//! Repairs every line that is typed, as if it had been said. Each costs one request.
//!
//! usage: repair MODEL

use std::error::Error;
use std::time::Instant;
use std::{env, io};

use gruve_events::{Event, UttId};
use gruve_openrouter::Key;
use gruve_spoken_order::{Service, Shaper};

// Waiting for a line blocks one thread. The connection needs another.
#[tokio::main(flavor = "multi_thread", worker_threads = 1)]
async fn main() -> Result<(), Box<dyn Error>> {
    let model = env::args().nth(1).ok_or("usage: repair MODEL")?;
    let shaper = Shaper::new(Service::new(model, Key::load()?)).map_err(|it| format!("{it:?}"))?;

    for line in io::stdin().lines() {
        let asked = Instant::now();
        let answer = shaper.shape(UttId(1), &line?).await;
        let took = asked.elapsed().as_millis();
        match answer {
            Event::Shaped { text, .. } => println!("{text} ({took} ms)"),
            other => println!("{other:?} ({took} ms)"),
        }
    }
    Ok(())
}
