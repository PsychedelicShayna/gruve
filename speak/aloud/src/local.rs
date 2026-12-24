//! The voice of this computer: `gruve-phonon`, a program that keeps its model in memory.

use std::cell::Cell;
use std::io::{self, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::thread;
use std::time::{Duration, Instant};

use gruve_events::Problem;

use crate::Voice;

const RATE: u32 = 24_000;
/// It takes as many as there are cores by itself, and then they wait for each other. On a busy
/// computer with 20 of them that is three times slower than this, and never faster.
const THREADS: &str = "4";
const GREETING: &[u8] = b"READY\n";
const MOST_BYTES: usize = 16 * 1024;
/// So many parts wait here, about ten seconds. The program waits when there are more.
const MOST_PARTS: usize = 64;
/// The first line after a start takes half a second longer than any other, so nobody hears it.
const WARM_UP: &str = "Yes.\n";
const ASK_AGAIN_AFTER: Duration = Duration::from_millis(50);
/// A slow computer needs about one second for the first part of a long sentence.
const LONGEST_WAIT: Duration = Duration::from_secs(10);

/// Speaks without a network and without a quota.
///
/// To interrupt it, its program is ended and started again. That takes a tenth of a second and
/// happens right away, so the next sentence does not wait for it.
pub struct LocalVoice {
    program: PathBuf,
    model: PathBuf,
    longest_wait: Duration,
    running: Option<Program>,
}

impl LocalVoice {
    /// Starts the program, so that the first sentence comes soon. If it cannot be started, that is
    /// tried again for the first sentence.
    pub fn new(program: PathBuf, model: PathBuf) -> LocalVoice {
        LocalVoice::with_longest_wait(program, model, LONGEST_WAIT)
    }

    /// `longest_wait` is how long the program may give nothing before it counts as stuck.
    pub fn with_longest_wait(
        program: PathBuf,
        model: PathBuf,
        longest_wait: Duration,
    ) -> LocalVoice {
        let mut voice = LocalVoice {
            program,
            model,
            longest_wait,
            running: None,
        };
        voice.restart();
        voice
    }

    fn restart(&mut self) {
        // The old one goes first, because two models need twice the memory.
        self.running = None;
        self.running = Program::start(&self.program, &self.model).ok();
    }

    /// A program that has ended since the last sentence is started again.
    fn begin(&mut self, line: &str) -> Option<&mut Program> {
        let is_alive = |it: &mut Program| matches!(it.child.try_wait(), Ok(None));
        if !self.running.as_mut().is_some_and(is_alive) {
            self.restart();
        }
        let program = self.running.as_mut()?;
        program.write(line).ok()?;
        Some(program)
    }

    fn say_line(
        &mut self,
        line: &str,
        sink: &mut dyn FnMut(&[f32]) -> bool,
    ) -> Result<(), Problem> {
        let longest_wait = self.longest_wait;
        let said = match self.begin(line) {
            Some(program) => program.read_line(longest_wait, sink),
            None => Err(Problem::Voice),
        };
        if said != Ok(Said::All) {
            self.restart();
        }
        said.map(|_| ())
    }
}

impl Voice for LocalVoice {
    fn rate(&self) -> u32 {
        RATE
    }

    fn say(&mut self, sentence: &str, sink: &mut dyn FnMut(&[f32]) -> bool) -> Result<(), Problem> {
        // A line break would make two of it, and the program does not answer to an empty line.
        let words: Vec<_> = sentence.split_whitespace().collect();
        if words.is_empty() {
            return Ok(());
        }
        let line = words.join(" ") + "\n";
        let is_begun = Cell::new(false);
        let mut sink = |samples: &[f32]| {
            is_begun.set(is_begun.get() || !samples.is_empty());
            sink(samples)
        };

        let mut said = self.say_line(&line, &mut sink);
        if said == Err(Problem::Voice) && !is_begun.get() {
            // It can have ended at any time since the last sentence, so it gets a second try.
            said = self.say_line(&line, &mut sink);
        }
        said
    }
}

#[derive(PartialEq)]
enum Said {
    All,
    /// Nobody wants to hear the rest.
    Part,
}

struct Program {
    child: Child,
    input: ChildStdin,
    /// An empty part ends a line. It closes when the program has ended or sent something wrong.
    parts: Receiver<Vec<f32>>,
    /// Lines whose sound nobody wants, before the next one.
    unwanted: usize,
}

impl Program {
    fn start(program: &PathBuf, model: &PathBuf) -> io::Result<Program> {
        let mut child = Command::new(program)
            .arg(model)
            .env("RAYON_NUM_THREADS", THREADS)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(io::Error::other("no pipes"));
        };
        let (sender, parts) = sync_channel(MOST_PARTS);
        thread::spawn(move || read_parts(BufReader::new(output), &sender));

        let mut program = Program {
            child,
            input,
            parts,
            unwanted: 1,
        };
        program.write(WARM_UP)?;
        Ok(program)
    }

    fn write(&mut self, line: &str) -> io::Result<()> {
        self.input.write_all(line.as_bytes())?;
        self.input.flush()
    }

    fn read_line(
        &mut self,
        longest_wait: Duration,
        sink: &mut dyn FnMut(&[f32]) -> bool,
    ) -> Result<Said, Problem> {
        let mut last_sign = Instant::now();
        loop {
            let part = match self.parts.recv_timeout(ASK_AGAIN_AFTER) {
                Ok(part) => part,
                Err(RecvTimeoutError::Disconnected) => return Err(Problem::Voice),
                Err(RecvTimeoutError::Timeout) if last_sign.elapsed() > longest_wait => {
                    return Err(Problem::Timeout);
                }
                Err(RecvTimeoutError::Timeout) => {
                    if !sink(&[]) {
                        return Ok(Said::Part);
                    }
                    continue;
                }
            };

            let is_end = part.is_empty();
            if self.unwanted > 0 {
                self.unwanted -= usize::from(is_end);
                if !sink(&[]) {
                    return Ok(Said::Part);
                }
            } else if is_end {
                return Ok(Said::All);
            } else if !sink(&part) {
                return Ok(Said::Part);
            }
            // The sink can take its time.
            last_sign = Instant::now();
        }
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Reads until the program ends, says something that it should not, or nobody listens.
fn read_parts(mut output: impl Read, parts: &SyncSender<Vec<f32>>) {
    let mut greeting = [0; GREETING.len()];
    if output.read_exact(&mut greeting).is_err() || greeting != GREETING {
        return;
    }

    let mut length = [0; 4];
    while output.read_exact(&mut length).is_ok() {
        let length = u32::from_le_bytes(length) as usize;
        if length > MOST_BYTES || !length.is_multiple_of(4) {
            return;
        }
        let mut bytes = vec![0; length];
        if output.read_exact(&mut bytes).is_err() {
            return;
        }
        let (samples, _) = bytes.as_chunks::<4>();
        let samples = samples.iter().map(|it| f32::from_le_bytes(*it));
        let samples = samples.map(|it| if it.is_finite() { it } else { 0.0 });
        if parts.send(samples.collect()).is_err() {
            return;
        }
    }
}
