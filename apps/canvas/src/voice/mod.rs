//! The assistant's voice: sentences go to a speech engine, and the sound goes to the viewport the person is using.
//!
//! An engine is a program that never plays anything itself. It prints `READY`, then reads one sentence per line. Its
//! answer to each is sound in frames: a little-endian `u32` with the number of bytes, then that many bytes of mono
//! 32-bit float samples at 24 kHz. A frame of zero bytes ends the sentence. GRUVE's `bnuuy-phonon` speaks this. A
//! script that starts an engine has to `exec` it, because only the program itself is ended with the canvas.

mod ears;
mod sentences;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow, ensure};
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdout, Command};
use tokio::sync::mpsc::{self, Receiver, Sender, UnboundedReceiver, UnboundedSender};
use tokio::task::JoinHandle;
use tokio::time::timeout;

use crate::hub::Hub;
use ears::Ears;
pub use ears::{Ear, Sound};
pub use sentences::Sentences;

/// A piece of what the assistant says.
#[derive(Clone, Debug, PartialEq)]
pub struct Sentence {
    /// The assistant's text this belongs to, as the viewports know it.
    pub line: String,
    /// Where it stands in that text, counted in UTF-16 units like the viewports do.
    pub from: usize,
    pub to: usize,
    pub text: String,
}

pub struct Voice {
    /// Sentences with the round they belong to.
    orders: UnboundedSender<(u64, Sentence)>,
    ears: Ears,
}

impl Voice {
    pub fn start(hub: Arc<Hub>, command: Vec<String>) -> Self {
        let (orders, given) = mpsc::unbounded_channel();
        let ears = Ears::default();
        tokio::spawn(Speaker { hub, command, ears: ears.clone(), engine: None, queue: VecDeque::new() }.run(given));
        Self { orders, ears }
    }

    pub fn say(&self, sentence: Sentence) {
        // The receiver only goes away with the process.
        let _ = self.orders.send((self.ears.expect(), sentence));
    }

    /// Silence at once, also from what is already on its way.
    pub fn hush(&self) {
        self.ears.hush();
    }

    /// Whether something is being said, or going to be.
    pub fn busy(&self) -> bool {
        self.ears.busy()
    }

    /// Tells a viewport that its wish has been dealt with, after everything that was put on its way before.
    pub fn answer(&self, ear: &Ear, goes_on: bool) {
        ear.put(Sound::Answer { goes_on });
    }

    /// Adds a viewport. It hears the voice when no other one is there or when it is used.
    pub fn stand_by(&self, ear: &Arc<Ear>) {
        self.ears.stand_by(ear);
    }

    /// Removes a viewport that went away. Another one says the rest.
    pub fn leave(&self, ear: &Arc<Ear>) {
        self.ears.leave(ear);
    }

    /// Moves the voice to a viewport: always if it `takes` it, or else only if nothing is being said elsewhere.
    pub fn listen(&self, ear: &Arc<Ear>, takes: bool) {
        self.ears.listen(ear, takes);
    }
}

/// The engine that `name` stands for, or the program and its arguments.
pub fn command(name: &str) -> anyhow::Result<Vec<String>> {
    if name != "phonon" {
        let words: Vec<_> = name.split_whitespace().map(str::to_owned).collect();
        ensure!(!words.is_empty(), "--voice needs the name of a program");
        return Ok(words);
    }
    let data = crate::data_dir().context("there is no home directory to look for the voice in")?;
    let model: PathBuf = data.join("bnuuy-tts/phonon-31m-en");
    ensure!(model.is_dir(), "Phonon's voice is not installed: there is no {}", model.display());
    Ok(vec!["bnuuy-phonon".into(), model.display().to_string()])
}

struct Speaker {
    hub: Arc<Hub>,
    command: Vec<String>,
    ears: Ears,
    engine: Option<Engine>,
    /// What is still to be said after the current sentence.
    queue: VecDeque<(u64, Sentence)>,
}

impl Speaker {
    async fn run(mut self, mut orders: UnboundedReceiver<(u64, Sentence)>) {
        self.engine = Some(Engine::launch(&self.command));
        loop {
            let late = self.engine.as_ref().and_then(|engine| engine.late);
            tokio::select! {
                order = orders.recv() => match order {
                    Some(order) => self.queue.push_back(order),
                    None => return,
                },
                frame = next_frame(&mut self.engine, &self.ears) => {
                    // What this means depends on whether something else is to be said already.
                    while let Ok(order) = orders.try_recv() {
                        self.queue.push_back(order);
                    }
                    self.pass_on(frame);
                }
                () = until(late) => self.engine = None,
            }
            self.go_on();
        }
    }

    fn pass_on(&mut self, frame: Result<Vec<u8>, String>) {
        let Some(engine) = &mut self.engine else { return };
        let samples = match frame {
            Ok(samples) => samples,
            Err(problem) => {
                let wanted = engine.round.filter(|round| self.ears.want(*round));
                let missed = !engine.warm || wanted.is_some();
                self.engine = None;
                self.queue.retain(|(round, _)| self.ears.want(*round));
                // If nobody was going to hear it, what comes next simply gets a new engine.
                if missed || self.queue.is_empty() {
                    let round = wanted.or(self.queue.front().map(|(round, _)| *round));
                    let count = self.queue.len() + usize::from(wanted.is_some());
                    self.queue.clear();
                    round.into_iter().for_each(|round| self.ears.give_up(round, count));
                    self.hub.tell(json!({"type": "problem", "text": problem}));
                }
                return;
            }
        };
        let ends = samples.is_empty();
        match engine.round {
            Some(round) if ends => self.ears.end(round),
            Some(round) => self.ears.send(round, Sound::Samples(samples.into())),
            None => {}
        }
        if ends {
            (engine.busy, engine.warm) = (false, true);
        }
    }

    /// Starts the next sentence if nothing is being said.
    fn go_on(&mut self) {
        // An engine cannot be interrupted, but it is faster than speech. The rest of its sentence goes unheard.
        self.queue.retain(|(round, _)| self.ears.want(*round));
        if self.queue.is_empty() {
            return;
        }
        // A new one is busy with its warm-up.
        let engine = self.engine.get_or_insert_with(|| Engine::launch(&self.command));
        if engine.busy {
            // One that goes on for too long with what nobody wants to hear any more keeps new words waiting.
            if engine.round.is_some_and(|round| !self.ears.want(round)) {
                engine.late.get_or_insert_with(|| Instant::now() + LEFTOVER);
            }
            return;
        }
        let Some((round, sentence)) = self.queue.pop_front() else { return };
        engine.say(&sentence.text);
        engine.round = Some(round);
        self.ears.send(round, Sound::Begins(sentence));
    }
}

/// Never resolves while the engine has nothing to say, or while the viewport is far behind.
async fn next_frame(engine: &mut Option<Engine>, ears: &Ears) -> Result<Vec<u8>, String> {
    let Some(engine) = engine else { return std::future::pending().await };
    if engine.round.is_some_and(|round| ears.want(round)) {
        ears.room().await;
    }
    engine.frames.recv().await.unwrap_or_else(|| Err(STOPPED.into()))
}

async fn until(late: Option<Instant>) {
    match late {
        Some(late) => tokio::time::sleep_until(late.into()).await,
        None => std::future::pending().await,
    }
}

const STOPPED: &str = "The voice stopped. It starts again with the next words.";

/// How long an engine may take to be ready, to take a sentence, and for each piece of its answer.
const START: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 30 });
const PATIENCE: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 10 });

/// How long it may work on one sentence altogether, how much sound that may be, and how long it may keep new words waiting
/// for the end of one that nobody wants to hear any more.
const ANSWER: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 60 });
const MOST: usize = 120 * 96_000;
const LEFTOVER: Duration = Duration::from_millis(if cfg!(test) { 500 } else { 5000 });
/// The largest piece of sound, in bytes. Something that is not this protocol would otherwise ask for gigabytes.
const FRAME: usize = 1 << 20;

/// A running engine. All waiting for it happens in a task of its own, so that a hung one never keeps anyone waiting.
struct Engine {
    texts: UnboundedSender<String>,
    frames: Receiver<Result<Vec<u8>, String>>,
    busy: bool,
    /// Who is to hear what it says now: nobody during the warm-up.
    round: Option<u64>,
    /// It has said something before.
    warm: bool,
    /// When it has to be replaced, because it does not come to an end.
    late: Option<Instant>,
    task: JoinHandle<()>,
}

impl Drop for Engine {
    fn drop(&mut self) {
        // The process ends with it.
        self.task.abort();
    }
}

impl Engine {
    fn launch(command: &[String]) -> Self {
        let (texts, given) = mpsc::unbounded_channel();
        // A few frames ahead are enough. Beyond that, the engine waits.
        let (sender, frames) = mpsc::channel(8);
        let command = command.to_vec();
        let task = tokio::spawn(async move {
            if let Err(problem) = serve(&command, given, &sender).await {
                let _ = sender.send(Err(problem)).await;
            }
        });
        let mut engine = Self { texts, frames, busy: false, round: None, warm: false, late: None, task };
        // The first sentence takes an engine much longer than the others, so that one is not for anybody.
        engine.say("Hello.");
        engine
    }

    fn say(&mut self, text: &str) {
        (self.busy, self.late) = (true, None);
        // If it is gone, the frames say so.
        let _ = self.texts.send(text.to_owned());
    }
}

async fn serve(
    command: &[String],
    mut texts: UnboundedReceiver<String>,
    frames: &Sender<Result<Vec<u8>, String>>,
) -> Result<(), String> {
    let started = async {
        let mut child = Command::new(&command[0])
            .args(&command[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("starting {}", command[0]))?;
        let input = child.stdin.take().context("no input")?;
        let mut output = BufReader::new(child.stdout.take().context("no output")?);
        let mut line = String::new();
        // Something else could print without end.
        (&mut output).take(100).read_line(&mut line).await?;
        ensure!(line.trim() == "READY", "{} did not say that it is ready", command[0]);
        anyhow::Ok((child, input, output))
    };
    let started = timeout(START, started).await.unwrap_or_else(|_| Err(anyhow!("it took too long")));
    let (_child, mut input, mut output) = started.map_err(|e| format!("The voice could not start: {e:#}"))?;
    let mut patience = START;
    while let Some(text) = texts.recv().await {
        let write = async {
            input.write_all(format!("{text}\n").as_bytes()).await?;
            input.flush().await
        };
        let hung = |_| "The voice did not answer any more. It starts again with the next words.".to_owned();
        timeout(patience, write).await.map_err(hung)?.map_err(|_| STOPPED)?;
        // Only the time it takes itself counts, and not that of a viewport that is behind.
        let (mut time, mut size) = (Duration::ZERO, 0);
        loop {
            let began = Instant::now();
            let frame = timeout(patience, read_frame(&mut output)).await.map_err(hung)??;
            time += began.elapsed();
            size += frame.len();
            if time > ANSWER.max(patience) || size > MOST {
                return Err("The voice did not come to an end. It starts again with the next words.".into());
            }
            let ends = frame.is_empty();
            if frames.send(Ok(frame)).await.is_err() {
                return Ok(());
            }
            if ends {
                break;
            }
        }
        patience = PATIENCE;
    }
    Ok(())
}

async fn read_frame(output: &mut BufReader<ChildStdout>) -> Result<Vec<u8>, String> {
    let length = output.read_u32_le().await.map_err(|_| STOPPED)? as usize;
    if length > FRAME || !length.is_multiple_of(4) {
        return Err(format!(
            "The voice sent a frame of {length} bytes, which cannot be sound. It starts again with the next words."
        ));
    }
    let mut samples = vec![0; length];
    output.read_exact(&mut samples).await.map_err(|_| STOPPED)?;
    Ok(samples)
}

#[cfg(test)]
mod tests;
