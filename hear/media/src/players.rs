//! Pauses the players that are playing, and lets exactly those go on later.
//!
//! Every player is asked at the same time and answers when it can, so one that hangs costs the
//! others nothing. While GRUVE keeps a player paused, it follows that player: as soon as it
//! plays or stops for another reason, the person has taken it over and it is let go.

use std::collections::HashMap;
use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use dbus::Message;
use rustix::event::{PollFd, PollFlags, Timespec, poll};

use crate::bus::{self, Bus, Heard, Lost, PlayerState};

/// How long a player may take to answer. Then its answer no longer counts.
const PATIENCE: Duration = Duration::from_secs(1);

// The orders, as they travel to the thread.
const PAUSE: u8 = b'p';
const RESUME: u8 = b'r';

/// Why a player, or the bus, was asked something.
enum Question {
    /// Who is there, to pause those that play?
    Names,
    /// Are you playing? Then pause.
    StateToPause,
    /// Are you still paused? Then go on.
    StateToResume,
    Pause,
    Play,
}

struct Asked {
    question: Question,
    player: String,
    until: Instant,
}

/// Where a player stands that GRUVE has paused. Players are known by the unique name of their
/// connection, which is never used again.
#[derive(Clone, Copy)]
enum Hold {
    /// Told to pause, but it has not said that it did. Some players never do.
    Pausing { since: Instant },
    /// It said that it is paused, so it will also say when that changes.
    Paused,
    /// Told to go on, but it has not said that it did.
    Resuming { since: Instant },
}

/// Conversation with the players over one connection to the bus.
struct Conductor {
    bus: Bus,
    asked: HashMap<u32, Asked>,
    holds: HashMap<String, Hold>,
}

fn is_recent(since: Instant) -> bool {
    since.elapsed() < PATIENCE
}

impl Conductor {
    fn expect(&mut self, call: u32, question: Question, player: &str) {
        let asked = Asked {
            question,
            player: player.to_owned(),
            until: Instant::now() + PATIENCE,
        };
        self.asked.insert(call, asked);
    }

    fn let_go(&mut self, player: &str) {
        if self.holds.remove(player).is_some() {
            self.bus.unfollow(player);
        }
    }

    fn pause_player(&mut self, player: &str) {
        let hold = Hold::Pausing {
            since: Instant::now(),
        };
        // It is followed before it pauses, so that nothing it says is missed.
        if self.holds.insert(player.to_owned(), hold).is_none() {
            self.bus.follow(player);
        }
        let call = self.bus.pause(player);
        self.expect(call, Question::Pause, player);
    }

    fn resume_player(&mut self, player: &str) {
        let hold = Hold::Resuming {
            since: Instant::now(),
        };
        self.holds.insert(player.to_owned(), hold);
        let call = self.bus.play(player);
        self.expect(call, Question::Play, player);
    }

    fn pause_all(&mut self) {
        self.asked
            .retain(|_, asked| !matches!(asked.question, Question::StateToResume));

        // These may still say that they are paused, although they are about to play.
        let resuming: Vec<String> = self
            .holds
            .iter()
            .filter(|(_, hold)| matches!(hold, Hold::Resuming { since } if is_recent(*since)))
            .map(|(player, _)| player.clone())
            .collect();
        for player in resuming {
            self.pause_player(&player);
        }

        let call = self.bus.ask_names();
        self.expect(call, Question::Names, "");
    }

    fn resume_all(&mut self) {
        // Whoever has not been paused by now plays on.
        self.asked
            .retain(|_, asked| !matches!(asked.question, Question::Names | Question::StateToPause));

        for (player, hold) in self.holds.clone() {
            match hold {
                Hold::Paused => self.resume_player(&player),
                Hold::Pausing { .. } => {
                    let call = self.bus.ask_state(&player);
                    self.expect(call, Question::StateToResume, &player);
                }
                Hold::Resuming { since } if is_recent(since) => {}
                Hold::Resuming { .. } => self.let_go(&player),
            }
        }
    }

    fn may_go_on(&self, player: &str, state: PlayerState) -> bool {
        match (self.holds.get(player), state) {
            // It may have said so by itself while this answer was on its way.
            (Some(Hold::Pausing { .. } | Hold::Paused), PlayerState::Paused) => true,
            // It has not got round to pausing yet.
            (Some(Hold::Pausing { since }), PlayerState::Playing) => is_recent(*since),
            _ => false,
        }
    }

    fn take_answer(&mut self, asked: Asked, message: Option<Message>) {
        let state = message.as_ref().and_then(bus::read_state_answer);

        match (asked.question, message) {
            (Question::Names, Some(message)) => {
                for name in bus::read_player_names(&message) {
                    let call = self.bus.ask_state(&name);
                    self.expect(call, Question::StateToPause, &name);
                }
            }
            (Question::StateToPause, Some(message)) => {
                if let (Some(PlayerState::Playing), Some(player)) = (state, message.sender()) {
                    self.pause_player(&player);
                }
            }
            (Question::StateToResume, _) => {
                match state.is_some_and(|state| self.may_go_on(&asked.player, state)) {
                    true => self.resume_player(&asked.player),
                    false => self.let_go(&asked.player),
                }
            }
            (Question::Pause | Question::Play, None) => self.let_go(&asked.player),
            _ => {}
        }
    }

    fn note_state(&mut self, player: &str, state: PlayerState) {
        let Some(hold) = self.holds.get_mut(player) else {
            return;
        };
        match (*hold, state) {
            (Hold::Pausing { .. }, PlayerState::Paused) => *hold = Hold::Paused,
            // Said before it did what it was told.
            (Hold::Pausing { .. }, PlayerState::Playing)
            | (Hold::Resuming { .. } | Hold::Paused, PlayerState::Paused) => {}
            _ => self.let_go(player),
        }
    }

    fn hear(&mut self) -> Result<(), Lost> {
        for heard in self.bus.hear()? {
            match heard {
                Heard::Answer { call, message } => {
                    if let Some(asked) = self.asked.remove(&call) {
                        self.take_answer(asked, message);
                    }
                }
                Heard::StateChanged { player, state } => self.note_state(&player, state),
            }
        }
        Ok(())
    }

    fn give_up_waiting(&mut self) {
        let now = Instant::now();
        let late: Vec<Asked> = self
            .asked
            .extract_if(|_, asked| asked.until <= now)
            .map(|(_, asked)| asked)
            .collect();

        for asked in late {
            // Whether it is still paused stays unknown, and a pause may still come.
            if matches!(asked.question, Question::StateToResume | Question::Play) {
                self.let_go(&asked.player);
            }
        }
    }

    fn next_deadline(&self) -> Option<Instant> {
        self.asked.values().map(|asked| asked.until).min()
    }
}

/// Waits for an order, for the bus, or for the next deadline.
fn wait(orders: Option<&PipeReader>, conductor: Option<&Conductor>) -> io::Result<bool> {
    let left = conductor
        .and_then(Conductor::next_deadline)
        .map(|deadline| deadline.saturating_duration_since(Instant::now()))
        .map(|left| Timespec::try_from(left).expect("a second fits"));

    let mut sources = vec![];
    sources.extend(orders.map(|orders| PollFd::new(orders, PollFlags::IN)));
    sources.extend(conductor.map(|conductor| conductor.bus.watch()));
    match poll(&mut sources, left.as_ref()) {
        Ok(_) | Err(rustix::io::Errno::INTR) => {}
        Err(why) => return Err(why.into()),
    }
    Ok(orders.is_some() && !sources[0].revents().is_empty())
}

fn connect() -> Option<Conductor> {
    match Bus::connect() {
        Ok(bus) => Some(Conductor {
            bus,
            asked: HashMap::new(),
            holds: HashMap::new(),
        }),
        Err(why) => {
            eprintln!("gruve-media: cannot reach the players: {why}");
            None
        }
    }
}

/// Carries out orders until there can be no more, and then what is left of the last one.
fn follow_orders(orders: PipeReader) -> io::Result<()> {
    let mut orders = Some(orders);
    let mut conductor: Option<Conductor> = None;

    while orders.is_some() || conductor.as_ref().is_some_and(|it| !it.asked.is_empty()) {
        let has_order = wait(orders.as_ref(), conductor.as_ref())?;

        if let Some(open) = &mut conductor {
            if open.hear().is_ok() {
                open.give_up_waiting();
            } else {
                eprintln!("gruve-media: lost the players");
                conductor = None;
            }
        }

        let mut order = [0];
        let Some(reader) = orders.as_mut().filter(|_| has_order) else {
            continue;
        };
        if reader.read(&mut order)? == 0 {
            orders = None;
            continue;
        }

        conductor = conductor.or_else(connect);
        match (&mut conductor, order[0]) {
            (Some(conductor), PAUSE) => conductor.pause_all(),
            (Some(conductor), RESUME) => conductor.resume_all(),
            _ => {}
        }
    }
    Ok(())
}

pub struct Players {
    orders: Option<PipeWriter>,
    thread: Option<JoinHandle<()>>,
}

impl Players {
    /// Connects to the bus only with the first order.
    pub fn open() -> io::Result<Players> {
        let (reader, writer) = io::pipe()?;
        let thread = thread::Builder::new()
            .name("players".into())
            .spawn(move || {
                if let Err(why) = follow_orders(reader) {
                    eprintln!("gruve-media: no longer looks after players: {why}");
                }
            })?;

        Ok(Players {
            orders: Some(writer),
            thread: Some(thread),
        })
    }

    fn order(&self, order: u8) {
        // It fails only if the thread is gone, and then it has said so.
        let _ = self
            .orders
            .as_ref()
            .map(|mut orders| orders.write(&[order]));
    }

    pub fn pause(&self) {
        self.order(PAUSE);
    }

    pub fn resume(&self) {
        self.order(RESUME);
    }
}

impl Drop for Players {
    fn drop(&mut self) {
        self.orders = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
