//! Asks the judge about every line that is typed, as if it had been said after a wake phrase.

use std::error::Error;
use std::io;
use std::time::Instant;

use gruve_events::{AskId, Began, Event, Phrase};
use gruve_judge::{Heard, Judge, Key, Service};

// Waiting for a line blocks one thread. The connection needs another.
#[tokio::main(flavor = "multi_thread", worker_threads = 1)]
async fn main() -> Result<(), Box<dyn Error>> {
    let judge = Judge::start(Service::new(Key::load()?)).await?;

    for sentence in io::stdin().lines() {
        let heard = Heard {
            assistant_waits_for: None,
            earlier: Vec::new(),
            started_by: Began::Wake(Phrase::Computer),
            utterance: sentence?,
            silence_ms: 1_200,
            pc_is_playing_sound: false,
        };

        let asked = Instant::now();
        let answer = judge.ask(AskId(1), &heard).await;
        let took = asked.elapsed().as_millis();
        match answer {
            Event::JudgeAnswer {
                complete,
                for_us,
                needs_speech,
                ..
            } => println!(
                "complete {complete}, for us {for_us}, needs speech {needs_speech} ({took} ms)"
            ),
            other => println!("{other:?} ({took} ms)"),
        }
    }
    Ok(())
}
