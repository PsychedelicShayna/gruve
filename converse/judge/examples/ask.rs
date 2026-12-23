//! Asks the judge about a sentence, as if it had been said after a wake phrase.

use gruve_events::{AskId, Began, Event, Phrase};
use gruve_judge::{Heard, Judge, Key, Service};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let sentence: Vec<_> = std::env::args().skip(1).collect();
    let judge = Judge::start(Service::new(Key::load()?)).await?;

    let heard = Heard {
        assistant_waits_for: None,
        earlier: Vec::new(),
        started_by: Began::Wake(Phrase::Computer),
        utterance: sentence.join(" "),
        silence_ms: 1_200,
        pc_is_playing_sound: false,
    };

    match judge.ask(AskId(1), &heard).await {
        Event::JudgeAnswer {
            complete,
            for_us,
            needs_speech,
            ..
        } => println!("complete {complete}, for us {for_us}, needs speech {needs_speech}"),
        other => println!("{other:?}"),
    }
    Ok(())
}
