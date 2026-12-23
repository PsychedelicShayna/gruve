//! The assistant's voice: sentences go to a speech engine, and the sound goes to the viewport the person is using.
//!
//! An engine is a program that never plays anything itself. It prints `READY`, then reads one sentence per line. Its
//! answer to each is sound in frames: a little-endian `u32` with the number of bytes, then that many bytes of mono
//! 32-bit float samples at 24 kHz. A frame of zero bytes ends the sentence. GRUVE's `bnuuy-phonon` speaks this.

mod sentences;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, bail, ensure};
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

use crate::hub::Hub;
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

/// What a viewport hears, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Sound {
    Begins(Sentence),
    Samples(Vec<u8>),
    Ends,
    /// Falls silent at once and forgets what has not been played.
    Hush,
}

enum Order {
    Say(Sentence),
    Hush,
}

pub struct Voice {
    orders: UnboundedSender<Order>,
    ears: Ears,
}

/// The viewports that can play sound. Only the last one does, or the same words would come from several places.
#[derive(Clone, Default)]
struct Ears(Arc<Mutex<Vec<UnboundedSender<Sound>>>>);

impl Ears {
    fn all(&self) -> std::sync::MutexGuard<'_, Vec<UnboundedSender<Sound>>> {
        let mut ears = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        ears.retain(|ear| !ear.is_closed());
        ears
    }

    fn send(&self, sound: Sound) {
        if let Some(ear) = self.all().last() {
            let _ = ear.send(sound);
        }
    }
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
        let _ = self.orders.send(Order::Say(sentence));
    }

    pub fn hush(&self) {
        let _ = self.orders.send(Order::Hush);
    }

    /// Lets a viewport hear the voice. The one that called this last is the one that does.
    pub fn listen(&self, ear: &UnboundedSender<Sound>) {
        let mut ears = self.ears.all();
        if ears.last().is_some_and(|last| last.same_channel(ear)) {
            return;
        }
        // Whatever the other one was still playing would go on beside the new one.
        if let Some(last) = ears.last() {
            let _ = last.send(Sound::Hush);
        }
        ears.retain(|other| !other.same_channel(ear));
        ears.push(ear.clone());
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
    queue: VecDeque<Sentence>,
}

impl Speaker {
    async fn run(mut self, mut orders: UnboundedReceiver<Order>) {
        self.wake().await;
        loop {
            tokio::select! {
                order = orders.recv() => match order {
                    Some(Order::Say(sentence)) => self.queue.push_back(sentence),
                    Some(Order::Hush) => {
                        self.queue.clear();
                        // An engine cannot be interrupted, but it is faster than speech. The rest goes unheard.
                        if let Some(engine) = &mut self.engine {
                            engine.unheard = true;
                        }
                        self.ears.send(Sound::Hush);
                    }
                    None => return,
                },
                samples = next_frame(&mut self.engine) => self.pass_on(samples),
            }
            self.go_on().await;
        }
    }

    fn pass_on(&mut self, frame: Option<Vec<u8>>) {
        let Some(engine) = &mut self.engine else { return };
        let Some(samples) = frame else {
            self.engine = None;
            self.ears.send(Sound::Ends);
            return self.fail("The voice stopped. It starts again with the next words.");
        };
        let ends = samples.is_empty();
        if !engine.unheard {
            self.ears.send(if ends { Sound::Ends } else { Sound::Samples(samples) });
        }
        engine.busy = !ends;
    }

    /// Starts the next sentence if nothing is being said.
    async fn go_on(&mut self) {
        if self.queue.is_empty() || self.engine.as_ref().is_some_and(|engine| engine.busy) || !self.wake().await {
            return;
        }
        // Waking the engine makes it busy with its warm-up.
        let Some(engine) = self.engine.as_mut().filter(|engine| !engine.busy) else { return };
        let Some(sentence) = self.queue.pop_front() else { return };
        match engine.say(&sentence.text).await {
            Ok(()) => {
                engine.unheard = false;
                self.ears.send(Sound::Begins(sentence));
            }
            Err(_) => self.pass_on(None),
        }
    }

    async fn wake(&mut self) -> bool {
        if self.engine.is_none() {
            match Engine::launch(&self.command).await {
                Ok(engine) => self.engine = Some(engine),
                Err(error) => self.fail(&format!("The voice could not start: {error:#}")),
            }
        }
        self.engine.is_some()
    }

    fn fail(&mut self, problem: &str) {
        self.queue.clear();
        self.hub.tell(json!({"type": "problem", "text": problem}));
    }
}

/// Never resolves while the engine has nothing to say, so that `select!` keeps waiting for orders.
async fn next_frame(engine: &mut Option<Engine>) -> Option<Vec<u8>> {
    match engine {
        Some(engine) => engine.frames.recv().await,
        None => std::future::pending().await,
    }
}

struct Engine {
    input: ChildStdin,
    /// Ends when the engine does.
    frames: UnboundedReceiver<Vec<u8>>,
    busy: bool,
    unheard: bool,
    /// Ends the process when dropped.
    _child: Child,
}

impl Engine {
    async fn launch(command: &[String]) -> anyhow::Result<Self> {
        let mut child = Command::new(&command[0])
            .args(&command[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("starting {}", command[0]))?;
        let input = child.stdin.take().context("no input")?;
        let mut output = BufReader::new(child.stdout.take().context("no output")?);
        let ready = async {
            let mut line = String::new();
            output.read_line(&mut line).await?;
            ensure!(line.trim() == "READY", "{} did not say that it is ready", command[0]);
            Ok(())
        };
        tokio::time::timeout(Duration::from_secs(30), ready).await.context("it took too long")??;
        let (sender, frames) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Ok(frame) = read_frame(&mut output).await {
                if sender.send(frame).is_err() {
                    return;
                }
            }
        });
        let mut engine = Self { input, frames, busy: false, unheard: true, _child: child };
        // The first sentence takes an engine much longer than the others, so that one is not for anybody.
        engine.say("Hello.").await?;
        Ok(engine)
    }

    async fn say(&mut self, text: &str) -> anyhow::Result<()> {
        self.busy = true;
        self.input.write_all(format!("{text}\n").as_bytes()).await?;
        Ok(self.input.flush().await?)
    }
}

async fn read_frame(output: &mut BufReader<ChildStdout>) -> anyhow::Result<Vec<u8>> {
    let length = output.read_u32_le().await? as usize;
    // Something that is not this protocol would otherwise ask for gigabytes.
    if length > 1 << 20 || !length.is_multiple_of(4) {
        bail!("a frame of {length} bytes");
    }
    let mut samples = vec![0; length];
    output.read_exact(&mut samples).await?;
    Ok(samples)
}

#[cfg(test)]
mod tests;
