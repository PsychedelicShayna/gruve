//! A listener's program that hears what a test says. It speaks the real protocol over pipes in
//! memory. Its microphone counts samples as time passes, but only while it is open.

use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant as SystemInstant};

use gruve_converse::{ListenerLauncher, Program, Running, Stream};
use gruve_events::{Envelope, Event, Problem, SegId, VERSION, Witness};
use rustix::time::{ClockId, clock_gettime};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, DuplexStream, duplex};
use tokio::time::{Instant, sleep};

const PIPE_SIZE: usize = 1 << 20;
/// The microphone hands over this much at a time.
const PACE: Duration = Duration::from_millis(100);
const SAMPLES_PER_MS: u64 = 16;
/// The listener notices the end of speech so long after it.
const SILENCE: Duration = Duration::from_millis(750);
const RECOGNISING: Duration = Duration::from_millis(300);

/// What the recogniser makes of a recording that it is given.
#[derive(Clone, Debug)]
pub enum Whole {
    Text(&'static str),
    Fails,
    /// It never answers.
    Hangs,
}

struct Microphone {
    is_open: bool,
    /// Everything it ever heard.
    samples: Vec<i16>,
    loudness: i16,
    clip: VecDeque<i16>,
}

struct State {
    /// The same moment on the system's clock, by which the service counts too.
    began: SystemInstant,
    began_ms: u64,
    microphone: Microphone,
    /// Where the running program writes its events. Without a program there is none.
    events: Option<DuplexStream>,
    seq: u64,
    seg: u64,
    programs: usize,
    openings: usize,
    /// No program can be started.
    is_missing: bool,
    has_no_microphone: bool,
    /// The listener notices speech so long after its first sample.
    noticed_after: Duration,
    wholes: VecDeque<Whole>,
    /// The recordings that were to be recognised.
    asked: Vec<Vec<i16>>,
    /// How many of those were given up before their answer.
    given_up: usize,
}

impl State {
    /// A test's time can stand still while the computer works, so it can also be behind.
    fn now_ms(&self) -> u64 {
        let now = Instant::now().into_std();
        let passed = now.saturating_duration_since(self.began);
        let behind = self.began.saturating_duration_since(now);
        self.began_ms + passed.as_millis() as u64 - behind.as_millis() as u64
    }
}

#[derive(Clone)]
pub struct Room(Arc<Mutex<State>>);

/// A program without last words.
struct Presence;

impl Program for Presence {
    fn explain(&mut self) -> Pin<Box<dyn Future<Output = String> + Send + '_>> {
        Box::pin(async { "it crashed".to_owned() })
    }
}

impl Default for Room {
    fn default() -> Room {
        let now = clock_gettime(ClockId::Monotonic);
        let began_ms = Duration::new(now.tv_sec as u64, now.tv_nsec as u32).as_millis() as u64;
        Room(Arc::new(Mutex::new(State {
            began: SystemInstant::now(),
            began_ms,
            microphone: Microphone {
                is_open: false,
                samples: Vec::new(),
                loudness: 0,
                clip: VecDeque::new(),
            },
            events: None,
            seq: 0,
            seg: 0,
            programs: 0,
            openings: 0,
            is_missing: false,
            has_no_microphone: false,
            noticed_after: Duration::ZERO,
            wholes: VecDeque::new(),
            asked: Vec::new(),
            given_up: 0,
        })))
    }
}

impl Room {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    pub fn is_open(&self) -> bool {
        self.state().microphone.is_open
    }

    pub fn count_openings(&self) -> usize {
        self.state().openings
    }

    pub fn count_programs(&self) -> usize {
        self.state().programs
    }

    pub fn list_asked(&self) -> Vec<Vec<i16>> {
        self.state().asked.clone()
    }

    pub fn count_given_up(&self) -> usize {
        self.state().given_up
    }

    pub fn answer_wholes(&self, wholes: impl IntoIterator<Item = Whole>) {
        self.state().wholes.extend(wholes);
    }

    pub fn remove_program(&self, is_missing: bool) {
        self.state().is_missing = is_missing;
    }

    pub fn remove_microphone(&self, is_missing: bool) {
        self.state().has_no_microphone = is_missing;
    }

    pub fn notice_speech_after(&self, length: Duration) {
        self.state().noticed_after = length;
    }

    pub fn launcher(&self) -> ListenerLauncher {
        let room = self.clone();
        Box::new(move || {
            let room = room.clone();
            Box::pin(async move { room.start() })
        })
    }

    fn start(&self) -> anyhow::Result<Running> {
        let (events, listened) = duplex(PIPE_SIZE);
        {
            let mut state = self.state();
            if state.is_missing {
                anyhow::bail!("there is no such program");
            }
            state.programs += 1;
            state.seq = 0;
            state.seg = 0;
            state.microphone.samples.clear();
            state.microphone.is_open = false;
            state.events = Some(events);
        }
        let room = self.clone();
        let program = self.count_programs();
        tokio::spawn(async move { room.hear(program).await });

        let room = self.clone();
        Ok(Running {
            events: Box::new(listened),
            connect: Arc::new(move || {
                let (ours, theirs) = duplex(PIPE_SIZE);
                tokio::spawn(room.clone().answer(BufReader::new(ours)));
                Box::pin(async { Ok(Box::new(theirs) as Box<dyn Stream>) })
            }),
            program: Box::new(Presence),
        })
    }

    /// The program crashes.
    pub fn crash(&self) {
        let mut state = self.state();
        state.events = None;
        state.microphone.is_open = false;
    }

    async fn hear(&self, program: usize) {
        while self.count_programs() == program {
            sleep(PACE).await;
            let microphone = &mut self.state().microphone;
            if microphone.is_open {
                let count = PACE.as_millis() as usize * SAMPLES_PER_MS as usize;
                let loudness = microphone.loudness;
                let played = count.min(microphone.clip.len());
                microphone.samples.extend(microphone.clip.drain(..played));
                microphone
                    .samples
                    .extend(std::iter::repeat_n(loudness, count - played));
            }
        }
    }

    pub async fn publish(&self, event: Event) {
        let line = {
            let mut state = self.state();
            state.seq += 1;
            let envelope = Envelope {
                v: VERSION,
                seq: state.seq,
                mono_ms: state.now_ms(),
                audio: state.microphone.samples.len() as u64,
                cause: None,
                event,
            };
            format!("{}\n", serde_json::to_string(&envelope).unwrap())
        };
        // Out of the lock while it is written.
        let events = self.state().events.take();
        if let Some(mut events) = events {
            let _ = events.write_all(line.as_bytes()).await;
            self.state().events = Some(events);
        }
    }

    async fn answer(self, mut connection: BufReader<DuplexStream>) {
        let mut line = String::new();
        if connection.read_line(&mut line).await.unwrap_or(0) == 0 {
            return;
        }
        let request: Value = serde_json::from_str(&line).unwrap();
        if let Some(switch) = request["microphone"].as_str() {
            let is_open = switch == "open";
            let is_lost = {
                let mut state = self.state();
                let is_lost = is_open && state.has_no_microphone;
                state.microphone.is_open = is_open && !is_lost;
                state.openings += usize::from(is_open);
                is_lost
            };
            if is_open {
                self.publish(match is_lost {
                    true => Event::MicDown {
                        why: Problem::NoMicrophone,
                    },
                    false => Event::MicUp {
                        source: "room".to_owned(),
                    },
                })
                .await;
            }
            let _ = connection.write_all(b"\"done\"\n").await;
        } else if let Some(from) = request["samples"]["from"].as_u64() {
            self.stream(connection, from as usize).await;
        } else if let Some(count) = request["recognise"]["samples"].as_u64() {
            let mut bytes = vec![0; 2 * count as usize];
            connection.read_exact(&mut bytes).await.unwrap();
            let pairs = bytes.as_chunks().0.iter();
            let samples = pairs.map(|pair| i16::from_le_bytes(*pair)).collect();
            self.recognise(connection, samples).await;
        }
    }

    async fn stream(&self, mut connection: BufReader<DuplexStream>, from: usize) {
        let header = json!({"samples_from": from});
        let _ = connection.write_all(format!("{header}\n").as_bytes()).await;
        let mut next = from;
        loop {
            let (new, is_open) = {
                let microphone = &self.state().microphone;
                let new = microphone.samples.get(next..).unwrap_or_default().to_vec();
                (new, microphone.is_open)
            };
            next += new.len();
            let bytes: Vec<u8> = new.iter().flat_map(|sample| sample.to_le_bytes()).collect();
            if connection.write_all(&bytes).await.is_err() || !is_open {
                return;
            }
            sleep(PACE).await;
        }
    }

    async fn recognise(&self, mut connection: BufReader<DuplexStream>, samples: Vec<i16>) {
        let whole = {
            let mut state = self.state();
            state.asked.push(samples);
            state.wholes.pop_front()
        };
        let answer = match whole {
            Some(Whole::Text(text)) => json!({"text": text}),
            Some(Whole::Fails) => json!({"error": "broken"}),
            None => json!({"text": ""}),
            Some(Whole::Hangs) => {
                // Until whoever asked has gone.
                let _ = connection.read_u8().await;
                self.state().given_up += 1;
                return;
            }
        };
        sleep(RECOGNISING).await;
        let _ = connection.write_all(format!("{answer}\n").as_bytes()).await;
    }

    fn position(&self) -> u64 {
        self.state().microphone.samples.len() as u64
    }

    /// Something is heard for so long, and it returns when the listener knows its text. An empty
    /// text is a noise, and without a text the recogniser fails.
    pub async fn sound(&self, text: Option<&str>, length: Duration) {
        let seg = {
            let mut state = self.state();
            state.seg += 1;
            state.microphone.loudness = 1_000;
            SegId(state.seg)
        };
        let from = self.position();
        let until = Instant::now() + length;
        let noticed_after = self.state().noticed_after;
        sleep(noticed_after).await;
        self.publish(Event::SpeechStart { seg, sample: from }).await;
        while Instant::now() < until {
            let sample = self.position();
            let prob = 0.9;
            self.publish(Event::SpeechLevel { seg, sample, prob }).await;
            sleep(PACE.min(until - Instant::now())).await;
        }

        self.state().microphone.loudness = 0;
        let to = from + length.as_millis() as u64 * SAMPLES_PER_MS;
        sleep(SILENCE).await;
        self.publish(Event::SpeechEnd { seg, from, to }).await;
        sleep(RECOGNISING).await;
        self.publish(match text {
            Some(text) => Event::TextSegment {
                seg,
                rev: 1,
                text: text.to_owned(),
                last: true,
                witness: Witness::Unknown,
            },
            None => Event::TextFailed {
                seg,
                problem: Problem::Recognition,
            },
        })
        .await;
    }

    pub async fn play_clip(&self, samples: Vec<i16>, text: &str) {
        let length = Duration::from_millis((samples.len() as u64).div_ceil(SAMPLES_PER_MS));
        self.state().microphone.clip = samples.into();
        self.sound(Some(text), length).await;
    }

    pub async fn say(&self, text: &str) {
        self.sound(Some(text), Duration::from_secs(2)).await;
    }
}
