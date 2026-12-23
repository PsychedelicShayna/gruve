//! Asks the judge about every sentence of a file and prints how well it decides.
//!
//! Each sentence is asked three times, because the answers vary a little. This uses the stored
//! key and costs about a cent per file.

mod report;
mod sentences;

use std::time::Instant;

use anyhow::Context;
use gruve_events::{AskId, Event};
use gruve_judge::{Judge, Key, Service};

use report::{Answers, Asked, write_report};
use sentences::{Sentence, read_sentences};

async fn ask_all<'a>(judge: &Judge, sentences: &'a [Sentence]) -> Vec<Asked<'a>> {
    let mut asked = Vec::new();
    for sentence in sentences {
        let begun = Instant::now();
        let event = judge.ask(AskId(1), &sentence.make_heard()).await;
        let took = begun.elapsed();
        let answers = match event {
            Event::JudgeAnswer {
                complete,
                for_us,
                needs_speech,
                ..
            } => Some(Answers {
                complete,
                for_us,
                needs_speech,
            }),
            _ => None,
        };
        asked.push(Asked {
            sentence,
            answers,
            took,
        });
    }
    asked
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let path = std::env::args()
        .nth(1)
        .context("usage: gruve-judge-bench <file of sentences>")?;
    let file = std::fs::read_to_string(&path).with_context(|| path.clone())?;
    let sentences = read_sentences(&file).with_context(|| path.clone())?;
    let service = Service::new(Key::load()?);
    let model = service.model.clone();
    let judge = Judge::start(service).await?;

    let rounds = tokio::join!(
        ask_all(&judge, &sentences),
        ask_all(&judge, &sentences),
        ask_all(&judge, &sentences),
    );
    let asked: Vec<_> = [rounds.0, rounds.1, rounds.2]
        .into_iter()
        .flatten()
        .collect();

    println!(
        "Model `{model}`, the {} sentences of `{path}`, each asked three times.\n",
        sentences.len()
    );
    print!("{}", write_report(&asked));
    Ok(())
}
