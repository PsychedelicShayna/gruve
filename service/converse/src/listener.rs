//! The listener's program: starts it, opens and closes its microphone, and has it recognise what
//! was recorded.
//!
//! Its events come over a pipe, and everything else goes over its control socket. Once the program
//! is gone, another one is started, with longer and longer pauses if that does not help.

use std::collections::HashMap;
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use gruve_events::Envelope;
use serde::Deserialize;
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender, WeakUnboundedSender};
use tokio::sync::watch;
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::{Instant, sleep, timeout, timeout_at};

use crate::clock::Clock;
use crate::handle::{Arrived, Input};

/// Opening waits for the recorder to start, and closing for it to end.
const SWITCH_LIMIT: Duration = Duration::from_secs(10);
/// The program connects its socket before it loads the recogniser.
const START_LIMIT: Duration = Duration::from_secs(30);
const TRY_AGAIN_AFTER: Duration = Duration::from_millis(100);
/// Pauses before another start. After the last one it stays at that.
const PAUSES: [Duration; 4] = [
    Duration::from_secs(1),
    Duration::from_secs(5),
    Duration::from_secs(20),
    Duration::from_secs(60),
];
/// The samples that were heard before the microphone closed are read within this time.
const REST_LIMIT: Duration = Duration::from_secs(2);
/// A program that lasted this long was no failure.
const STEADY_AFTER: Duration = Duration::from_secs(60);
const STRANGE: &str = "the listener gave a strange answer";
/// The most samples that are handed on at once: a tenth of a second.
const MOST_SAMPLES: usize = 1_600;

pub trait Stream: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Stream for T {}

type Pending<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// Connects to the control socket.
pub type Connector = Arc<dyn Fn() -> Pending<anyhow::Result<Box<dyn Stream>>> + Send + Sync>;

/// A listener's program that runs.
pub struct Running {
    pub events: Box<dyn AsyncRead + Send + Unpin>,
    pub connect: Connector,
    /// Ends the program when dropped, and may know why it has ended.
    pub program: Box<dyn Program>,
}

pub trait Program: Send {
    /// Its last words, once it is gone.
    fn explain(&mut self) -> Pin<Box<dyn Future<Output = String> + Send + '_>>;
}

/// Starts the listener's program.
pub type ListenerLauncher = Box<dyn Fn() -> Pending<anyhow::Result<Running>> + Send + Sync>;

pub enum Report {
    /// The microphone can be opened.
    Ready,
    Event(Box<Envelope>),
    /// The first number is the position of the first sample.
    Samples(u64, Vec<i16>),
    /// Nothing if it could not be recognised.
    Text(u64, Option<String>),
    /// The program is gone, or could not be started.
    Gone(String),
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Answer {
    Done,
    SamplesFrom(u64),
    Text(String),
    Error(String),
}

#[derive(Clone)]
struct Reporter {
    /// Weak, because a conversation that nobody can reach any more has to end.
    inbox: WeakUnboundedSender<Arrived>,
    clock: Clock,
}

impl Reporter {
    fn tell(&self, report: Report) {
        if let Some(inbox) = self.inbox.upgrade() {
            // If this fails, the conversation is over.
            let _ = inbox.send(Arrived {
                input: Input::Listener(report),
                at_ms: self.clock.now_ms(),
            });
        }
    }
}

type Connection = BufReader<Box<dyn Stream>>;

async fn read_answer(connection: &mut Connection) -> anyhow::Result<Answer> {
    let mut line = String::new();
    if connection.read_line(&mut line).await? == 0 {
        bail!("the listener hung up");
    }
    match serde_json::from_str(&line)? {
        Answer::Error(why) => bail!(why),
        answer => Ok(answer),
    }
}

async fn request(connector: &Connector, request: serde_json::Value) -> anyhow::Result<Connection> {
    let mut connection = BufReader::new(connector().await?);
    connection
        .write_all(format!("{request}\n").as_bytes())
        .await?;
    Ok(connection)
}

async fn switch(connector: &Connector, is_open: bool) -> anyhow::Result<()> {
    let switch = if is_open { "open" } else { "close" };
    let switching = async {
        let mut connection = request(connector, json!({"microphone": switch})).await?;
        read_answer(&mut connection).await
    };
    let answer = timeout(SWITCH_LIMIT, switching)
        .await
        .context("the microphone hangs")??;
    match answer {
        Answer::Done => Ok(()),
        _ => bail!(STRANGE),
    }
}

/// Hands on what the microphone hears from `position` on until it closes, and moves it along.
async fn follow_samples(
    connector: &Connector,
    position: &mut u64,
    reporter: &Reporter,
) -> anyhow::Result<()> {
    let mut connection = request(connector, json!({"samples": {"from": *position}})).await?;
    let Answer::SamplesFrom(from) = read_answer(&mut connection).await? else {
        bail!(STRANGE);
    };
    *position = from;

    let mut bytes = Vec::new();
    loop {
        let most = (2 * MOST_SAMPLES - bytes.len()) as u64;
        let read = (&mut connection).take(most).read_buf(&mut bytes).await?;
        if read == 0 {
            return Ok(());
        }
        let (pairs, rest) = bytes.as_chunks();
        let samples: Vec<i16> = pairs.iter().map(|pair| i16::from_le_bytes(*pair)).collect();
        bytes = rest.to_vec();
        if !samples.is_empty() {
            let from = *position;
            *position += samples.len() as u64;
            reporter.tell(Report::Samples(from, samples));
        }
    }
}

/// Opens and closes the microphone as it is wanted. Ends only when it cannot be closed.
async fn run_microphone(
    connector: Connector,
    mut wanted: watch::Receiver<bool>,
    heard: watch::Receiver<u64>,
    reporter: Reporter,
) -> anyhow::Error {
    let mut position = 0;
    loop {
        if wanted.wait_for(|wanted| *wanted).await.is_err() {
            return std::future::pending().await;
        }
        // If this fails, the listener says so itself, as an event.
        let _ = switch(&connector, true).await;

        let is_closed = AtomicBool::new(false);
        let following = async {
            while !is_closed.load(Ordering::Relaxed) {
                if follow_samples(&connector, &mut position, &reporter)
                    .await
                    .is_err()
                {
                    // Where nobody has read for too long, the listener has forgotten the sound.
                    position = position.max(*heard.borrow());
                }
                sleep(TRY_AGAIN_AFTER).await;
            }
        };
        let closing = async {
            // Without a conversation, this whole task ends.
            let _ = wanted.wait_for(|wanted| !wanted).await;
            let closed = switch(&connector, false).await;
            is_closed.store(true, Ordering::Relaxed);
            closed
        };
        // What was heard until it closed is still read.
        let mut following = pin!(following);
        let closed = tokio::select! {
            closed = closing => closed,
            () = &mut following => Ok(()),
        };
        if let Err(why) = closed {
            return why.context("closing the microphone");
        }
        let _ = timeout(REST_LIMIT, following).await;
    }
}

async fn recognise(connector: Connector, samples: Vec<i16>) -> anyhow::Result<String> {
    let header = json!({"recognise": {"samples": samples.len()}});
    let mut connection = request(&connector, header).await?;
    let bytes: Vec<u8> = samples.iter().flat_map(|it| it.to_le_bytes()).collect();
    connection.write_all(&bytes).await?;
    match read_answer(&mut connection).await? {
        Answer::Text(text) => Ok(text),
        _ => bail!(STRANGE),
    }
}

async fn wait_for_socket(connector: &Connector) {
    while connector().await.is_err() {
        sleep(TRY_AGAIN_AFTER).await;
    }
}

enum Errand {
    Recognise(u64, Vec<i16>),
    GiveUp(u64),
}

/// Everything that outlasts one program.
struct Supervisor {
    launcher: ListenerLauncher,
    wanted: watch::Receiver<bool>,
    errands: UnboundedReceiver<Errand>,
    reporter: Reporter,
}

impl Supervisor {
    /// Runs one program to its end and returns why it ended. Notes when the microphone could be
    /// opened.
    async fn run_program(&mut self, ready_since: &mut Option<Instant>) -> anyhow::Error {
        let running = match timeout(START_LIMIT, (self.launcher)()).await {
            Ok(Ok(running)) => running,
            Ok(Err(why)) => return why,
            Err(_) => return anyhow!("it does not start"),
        };
        let Running {
            events,
            connect,
            mut program,
        } = running;
        let mut events = BufReader::new(events).lines();

        let ready = tokio::select! {
            ready = timeout(START_LIMIT, wait_for_socket(&connect)) => ready,
            // It says nothing before the microphone is open, so this is its end.
            _ = events.next_line() => return anyhow!(program.explain().await),
        };
        if ready.is_err() {
            return anyhow!("it does not answer");
        }
        *ready_since = Some(Instant::now());
        self.reporter.tell(Report::Ready);

        let (hear, heard) = watch::channel(0);
        let mut microphone = pin!(run_microphone(
            Arc::clone(&connect),
            self.wanted.clone(),
            heard,
            self.reporter.clone(),
        ));
        let mut recognising = JoinSet::new();
        let mut asked: HashMap<u64, AbortHandle> = HashMap::new();
        loop {
            tokio::select! {
                line = events.next_line() => match line {
                    Ok(Some(line)) => match serde_json::from_str::<Envelope>(&line) {
                        Ok(envelope) => {
                            hear.send_replace(envelope.audio);
                            self.reporter.tell(Report::Event(Box::new(envelope)));
                        }
                        Err(_) => return anyhow!("it says something that GRUVE does not know"),
                    },
                    _ => return anyhow!(program.explain().await),
                },
                why = &mut microphone => return why,
                Some(errand) = self.errands.recv() => match errand {
                    Errand::Recognise(id, samples) => {
                        let connector = Arc::clone(&connect);
                        let task = recognising
                            .spawn(async move { (id, recognise(connector, samples).await) });
                        asked.insert(id, task);
                    }
                    // This closes its connection, and the listener forgets it.
                    Errand::GiveUp(id) => if let Some(task) = asked.remove(&id) {
                        task.abort();
                    },
                },
                Some(done) = recognising.join_next() => if let Ok((id, text)) = done {
                    asked.remove(&id);
                    self.reporter.tell(Report::Text(id, text.ok()));
                },
            }
        }
    }

    /// Nothing can be recognised meanwhile.
    async fn pause(&mut self, length: Duration) {
        let until = Instant::now() + length;
        while let Ok(Some(errand)) = timeout_at(until, self.errands.recv()).await {
            if let Errand::Recognise(id, _) = errand {
                self.reporter.tell(Report::Text(id, None));
            }
        }
    }

    async fn run(mut self) {
        let mut failures = 0;
        while self.reporter.inbox.upgrade().is_some() {
            let mut ready_since = None;
            let why = self.run_program(&mut ready_since).await;
            if ready_since.is_some_and(|since: Instant| since.elapsed() >= STEADY_AFTER) {
                failures = 0;
            }
            self.reporter.tell(Report::Gone(format!("{why:#}")));
            self.pause(PAUSES[failures]).await;
            failures = (failures + 1).min(PAUSES.len() - 1);
        }
    }
}

pub struct Listener {
    is_wanted: watch::Sender<bool>,
    errands: UnboundedSender<Errand>,
    supervisor: Option<Supervisor>,
    /// Owns the program, so both end together.
    task: Option<AbortHandle>,
}

impl Listener {
    /// What the program tells arrives in `inbox`.
    pub fn new(
        launcher: ListenerLauncher,
        inbox: WeakUnboundedSender<Arrived>,
        clock: Clock,
    ) -> Listener {
        let (is_wanted, wanted) = watch::channel(false);
        let (errands, its_errands) = mpsc::unbounded_channel();
        let supervisor = Supervisor {
            launcher,
            wanted,
            errands: its_errands,
            reporter: Reporter { inbox, clock },
        };
        Listener {
            is_wanted,
            errands,
            supervisor: Some(supervisor),
            task: None,
        }
    }

    pub fn start(&mut self) {
        if let Some(supervisor) = self.supervisor.take() {
            self.task = Some(tokio::spawn(supervisor.run()).abort_handle());
        }
    }

    /// Opens the microphone, or closes it.
    pub fn open(&self, is_wanted: bool) {
        self.is_wanted.send_replace(is_wanted);
    }

    /// The answer is a [`Report::Text`] with the same number.
    pub fn recognise(&self, id: u64, samples: Vec<i16>) {
        let _ = self.errands.send(Errand::Recognise(id, samples));
    }

    /// Nobody waits for that answer any more.
    pub fn give_up(&self, id: u64) {
        let _ = self.errands.send(Errand::GiveUp(id));
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}
