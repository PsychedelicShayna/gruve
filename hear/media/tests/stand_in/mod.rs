//! Stand-ins for media players.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use dbus::arg::{PropMap, Variant};
use dbus::channel::Channel;
use dbus::{Message, MessageType};

const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

#[derive(Clone, Copy, Debug, Default)]
pub struct Manners {
    /// Never answers.
    pub hangs: bool,
    /// Answers Pause with an error, and plays on.
    pub refuses: bool,
    /// Neither answers Pause nor does it. It still tells its state.
    pub ignores: bool,
    /// Neither does nor answers anything once it was told to pause.
    pub turns_deaf: bool,
    /// Does what it is told without an answer.
    pub is_curt: bool,
    /// Hangs for this time when it is told to pause.
    pub freeze: Duration,
    /// Does what it is told, but does not tell others that its state changed.
    pub is_silent: bool,
    /// Tells that its state changed only when it is asked, right before the answer.
    pub tells_late: bool,
    /// Like that, but once it was told to pause, the answer never comes.
    pub tells_instead: bool,
    /// Fails once to say whether it plays, right after it was told to pause.
    pub stumbles: bool,
    /// Takes this long to say whether it plays.
    pub ponders: Duration,
    /// Does what it is told before it answers.
    pub acts_first: bool,
    /// Does nothing when it is told to play while it still plays.
    pub is_literal: bool,
    /// Answers at once, and does what it was told only after this time.
    pub delay: Duration,
}

struct Inside {
    channel: Channel,
    manners: Manners,
    state: Mutex<&'static str>,
    calls: Mutex<Vec<String>>,
    /// What it is going to do, in this order and not before its time.
    acts: Sender<(Instant, &'static str)>,
    has_stumbled: AtomicBool,
    is_over: AtomicBool,
}

pub struct Player {
    inside: Arc<Inside>,
    thread: Option<JoinHandle<()>>,
}

impl Inside {
    fn state(&self) -> &'static str {
        *self.state.lock().unwrap()
    }

    fn set_state(&self, state: &'static str) {
        let mut current = self.state.lock().unwrap();
        if *current == state {
            return;
        }
        *current = state;
        let manners = &self.manners;
        if !manners.is_silent && !manners.tells_late && !manners.tells_instead {
            self.tell(state);
        }
    }

    fn tell(&self, state: &str) {
        // Real players send the title along, before or after the state.
        let mut changes = PropMap::new();
        changes.insert("PlaybackStatus".into(), Variant(Box::new(state.to_owned())));
        changes.insert("Metadata".into(), Variant(Box::new("A song".to_owned())));
        changes.insert("Volume".into(), Variant(Box::new(0.5)));
        let signal = Message::new_signal(PATH, PROPERTIES, "PropertiesChanged")
            .unwrap()
            .append3(PLAYER, changes, Vec::<String>::new());
        self.channel.send(signal).unwrap();
    }

    fn answer(&self, call: &Message) {
        let member = call.member().unwrap().to_string();
        if &*call.interface().unwrap() == PROPERTIES {
            if self.manners.turns_deaf && !self.calls.lock().unwrap().is_empty() {
                return;
            }
            assert_eq!(call.get2(), (Some(PLAYER), Some("PlaybackStatus")));
            if self.manners.stumbles
                && !self.calls.lock().unwrap().is_empty()
                && !self.has_stumbled.swap(true, Ordering::Relaxed)
            {
                let answer = call.error(&"org.example.No".into(), c"Not now");
                self.channel.send(answer).unwrap();
                return;
            }
            thread::sleep(self.manners.ponders);
            let state = self.state();
            if self.manners.tells_late || self.manners.tells_instead {
                self.tell(state);
            }
            if self.manners.tells_instead && !self.calls.lock().unwrap().is_empty() {
                return;
            }
            let answer = call.method_return().append1(Variant(state));
            self.channel.send(answer).unwrap();
            return;
        }

        self.calls.lock().unwrap().push(member.clone());
        if self.manners.ignores || self.manners.turns_deaf {
            return;
        }
        if member == "Pause" {
            thread::sleep(self.manners.freeze);
        }
        if self.manners.refuses {
            let answer = call.error(&"org.example.No".into(), c"I would rather not");
            self.channel.send(answer).unwrap();
            return;
        }
        let state = match member.as_str() {
            "Pause" => "Paused",
            _ => "Playing",
        };
        if self.manners.acts_first {
            self.set_state(state);
        }
        if !self.manners.is_curt {
            self.channel.send(call.method_return()).unwrap();
        }
        let is_needless = self.manners.is_literal && self.state() == state;
        if self.manners.acts_first || is_needless {
            return;
        }
        let _ = self.acts.send((Instant::now() + self.manners.delay, state));
    }

    fn run(self: Arc<Self>) {
        while !self.is_over.load(Ordering::Relaxed) {
            let wait = Duration::from_millis(5);
            let Ok(message) = self.channel.blocking_pop_message(wait) else {
                return;
            };
            let Some(call) = message.filter(|it| it.msg_type() == MessageType::MethodCall) else {
                continue;
            };
            if !self.manners.hangs {
                self.answer(&call);
            }
        }
    }
}

#[allow(dead_code)]
impl Player {
    pub fn start(bus: &str, name: &str, state: &'static str, manners: Manners) -> Player {
        let mut channel = Channel::open_private(bus).unwrap();
        channel.register().unwrap();
        let name = format!("org.mpris.MediaPlayer2.{name}");
        let request = Message::call_with_args(
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "RequestName",
            (name, 0_u32),
        );
        let patience = Duration::from_secs(5);
        channel
            .send_with_reply_and_block(request, patience)
            .unwrap();

        let (acts, waiting_acts) = mpsc::channel();
        let inside = Arc::new(Inside {
            channel,
            manners,
            state: Mutex::new(state),
            calls: Mutex::default(),
            acts,
            has_stumbled: AtomicBool::new(false),
            is_over: AtomicBool::new(false),
        });
        thread::spawn({
            let inside = Arc::downgrade(&inside);
            move || {
                for (due, state) in waiting_acts {
                    thread::sleep(due.saturating_duration_since(Instant::now()));
                    if let Some(inside) = inside.upgrade() {
                        inside.set_state(state);
                    }
                }
            }
        });
        let thread = thread::spawn({
            let inside = Arc::clone(&inside);
            move || inside.run()
        });
        Player {
            inside,
            thread: Some(thread),
        }
    }

    pub fn state(&self) -> &'static str {
        self.inside.state()
    }

    /// What it was told to do, in order.
    pub fn calls(&self) -> Vec<String> {
        self.inside.calls.lock().unwrap().clone()
    }

    /// The person presses a button of the player itself.
    pub fn touch(&self, state: &'static str) {
        self.inside.set_state(state);
    }
}

impl Drop for Player {
    /// It quits, and its connection to the bus with it.
    fn drop(&mut self) {
        self.inside.is_over.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
