//! A private line protocol for one dictation. Only probabilities leave the judge.
use gruve_judge::{Judge, Key, Service};
use std::io::{self, BufRead, Write};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let judge = Judge::start(Service::new(Key::load()?)).await?;
    for line in io::stdin().lock().lines() {
        let pair = serde_json::from_str(&line?)?;
        let answer = judge.dictation(&pair).await.ok();
        writeln!(io::stdout().lock(), "{}", serde_json::to_string(&answer)?)?;
    }
    Ok(())
}
