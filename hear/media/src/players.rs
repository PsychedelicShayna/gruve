//! Pauses the players that are playing, and lets exactly those go on later.
//!
//! Every player is asked at the same time and answers when it can, so one that hangs costs the
//! others nothing. While GRUVE keeps a player paused, it follows that player: as soon as it
//! plays or stops for another reason, the person has taken it over and it is left alone.

use std::collections::HashMap;
use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use dbus::Message;
use rustix::event::{PollFd, PollFlags, Timespec, poll};

use crate::bus::{self, Bus, Heard, Lost, PlayerState};

/// How long a player may take to say that it plays, and then to pause. One that takes longer is
/// not paused, or was paused by somebody else.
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
    /// Did you pause? If not, it is not GRUVE's doing when you do so later.
    StateToConfirm,
    /// Are you still paused? Then go on.
    StateToResume,
    Pause,
    Play,
}

struct Asked {
    question: Question,
    player: String,
    /// When the answer no longer counts. A player that was told to pause has no limit: it does
    /// what it is told in order, so however late its answer is, the pause came first. Nobody
    /// waits for it, and without the answer it would stay paused forever.
    until: Option<Instant>,
}

impl Asked {
    fn still_counts(&self) -> bool {
        self.until.is_none_or(|until| until > Instant::now())
    }
}

/// Where a player stands since GRUVE has told it to pause. Players are known by the unique name
/// of their connection, which is never used again.
#[derive(Clone, Copy)]
enum Hold {
    /// Told to pause, but it has not said that it did. The time counts anew from its answer to
    /// the order, because one that froze has only begun then.
    Pausing { since: Instant },
    /// It took too long, and is being asked whether it paused.
    Overdue,
    /// It is paused, but it said so late or only when asked. So it may not know of the order yet,
    /// or it may not tell when it plays again. It is asked once more before it goes on.
    SeenPaused,
    /// It said that it is paused, so it will also say when that changes.
    Paused,
    /// Told to go on, but it has not said that it did. If it was still playing then, it may have
    /// ignored that, and pauses only now.
    Resuming { since: Instant, was_playing: bool },
    /// The person has started or stopped it since. It stays theirs until the next resume.
    TakenOver,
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
        let has_limit = matches!(question, Question::Names | Question::StateToPause);
        let asked = Asked {
            question,
            player: player.to_owned(),
            until: has_limit.then(|| Instant::now() + PATIENCE),
        };
        self.asked.insert(call, asked);
    }

    /// Answers to what this player was asked before must not change what happens now.
    fn forget_questions(&mut self, player: &str) {
        self.asked.retain(|_, asked| asked.player != player);
    }

    fn let_go(&mut self, player: &str) {
        self.forget_questions(player);
        if self.holds.remove(player).is_some() {
            self.bus.unfollow(player);
        }
    }

    fn hand_over(&mut self, player: &str) {
        self.let_go(player);
        self.holds.insert(player.to_owned(), Hold::TakenOver);
    }

    fn pause_player(&mut self, player: &str) {
        self.forget_questions(player);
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

    fn resume_player(&mut self, player: &str, was_playing: bool) {
        self.forget_questions(player);
        let hold = Hold::Resuming {
            since: Instant::now(),
            was_playing,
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
            .filter(|(_, hold)| matches!(hold, Hold::Resuming { .. }))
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
                Hold::Paused => self.resume_player(&player, false),
                Hold::Pausing { .. } | Hold::Overdue | Hold::SeenPaused => {
                    let call = self.bus.ask_state(&player);
                    self.expect(call, Question::StateToResume, &player);
                }
                Hold::Resuming { .. } => {}
                Hold::TakenOver => drop(self.holds.remove(&player)),
            }
        }
    }

    /// It has taken the order, so a pause that it announces soon is GRUVE's.
    fn note_order_taken(&mut self, player: &str) {
        let Some(hold) = self.holds.get_mut(player) else {
            return;
        };
        if matches!(hold, Hold::Pausing { .. } | Hold::Overdue) {
            *hold = Hold::Pausing {
                since: Instant::now(),
            };
        }
        self.asked.retain(|_, asked| {
            asked.player != player || !matches!(asked.question, Question::StateToConfirm)
        });
    }

    fn may_go_on(&self, player: &str, state: PlayerState) -> bool {
        match (self.holds.get(player), state) {
            // It has not got round to pausing yet.
            (Some(Hold::Pausing { since }), PlayerState::Playing) => is_recent(*since),
            (Some(Hold::Resuming { .. } | Hold::TakenOver) | None, _) => false,
            (Some(_), state) => state == PlayerState::Paused,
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
                let Some(player) = message.sender() else {
                    return;
                };
                match (self.holds.get(&*player), state) {
                    // It was paused already, so if it plays, the person has started it since.
                    (Some(Hold::SeenPaused | Hold::Paused | Hold::TakenOver), Some(state)) => {
                        self.note_state(&player, state);
                    }
                    (_, Some(PlayerState::Playing)) => self.pause_player(&player),
                    _ => {}
                }
            }
            (Question::StateToConfirm, _) => match state {
                Some(PlayerState::Paused) => self.note_state(&asked.player, PlayerState::Paused),
                _ => self.let_go(&asked.player),
            },
            (Question::StateToResume, _) => {
                match state.filter(|state| self.may_go_on(&asked.player, *state)) {
                    Some(state) => {
                        self.resume_player(&asked.player, state == PlayerState::Playing);
                    }
                    None => self.let_go(&asked.player),
                }
            }
            (Question::Pause, Some(_)) => self.note_order_taken(&asked.player),
            (Question::Pause | Question::Play, None) => self.let_go(&asked.player),
            _ => {}
        }
    }

    fn note_state(&mut self, player: &str, state: PlayerState) {
        let Some(hold) = self.holds.get_mut(player) else {
            return;
        };
        match (*hold, state) {
            (Hold::Pausing { .. }, PlayerState::Paused) => {
                *hold = Hold::Paused;
                // This is what it was asked, so its answer is no longer needed.
                if self.is_resuming(player) {
                    self.resume_player(player, false);
                }
            }
            (Hold::Overdue, PlayerState::Paused) => *hold = Hold::SeenPaused,
            // Said before it did what it was told.
            (Hold::Pausing { .. } | Hold::Overdue, PlayerState::Playing) => {}
            (
                Hold::Resuming {
                    was_playing: true, ..
                },
                PlayerState::Paused,
            ) => self.resume_player(player, false),
            (Hold::SeenPaused | Hold::Paused | Hold::Resuming { .. }, PlayerState::Paused) => {}
            (Hold::TakenOver, _) => {}
            (Hold::Resuming { .. }, _) => self.let_go(player),
            _ => self.hand_over(player),
        }
    }

    fn hear(&mut self) -> Result<(), Lost> {
        for heard in self.bus.hear()? {
            match heard {
                Heard::Answer { call, message } => {
                    if let Some(asked) = self.asked.remove(&call)
                        && asked.still_counts()
                    {
                        self.take_answer(asked, message);
                    }
                }
                Heard::StateChanged { player, state } => self.note_state(&player, state),
            }
        }
        Ok(())
    }

    /// Does what is due by now.
    fn keep_time(&mut self) {
        self.asked.retain(|_, asked| asked.still_counts());

        for (player, hold) in self.holds.clone() {
            match hold {
                Hold::Pausing { since } if !is_recent(since) => {
                    self.holds.insert(player.clone(), Hold::Overdue);
                    let call = self.bus.ask_state(&player);
                    self.expect(call, Question::StateToConfirm, &player);
                }
                // It has had its chance to go on.
                Hold::Resuming { since, .. } if !is_recent(since) => self.let_go(&player),
                _ => {}
            }
        }
    }

    fn next_deadline(&self) -> Option<Instant> {
        let answers = self.asked.values().filter_map(|asked| asked.until);
        let holds = self.holds.values().filter_map(|hold| match hold {
            Hold::Pausing { since } | Hold::Resuming { since, .. } => Some(*since + PATIENCE),
            _ => None,
        });
        answers.chain(holds).min()
    }

    /// Is this player asked whether it can go on?
    fn is_resuming(&self, player: &str) -> bool {
        let mut asked = self.asked.values();
        asked.any(|asked| {
            asked.player == player && matches!(asked.question, Question::StateToResume)
        })
    }

    fn is_resuming_any(&self) -> bool {
        self.holds.keys().any(|player| self.is_resuming(player))
    }
}

/// Waits for an order, for the bus, or for the next deadline. Returns whether there is an order,
/// or can be no more.
fn wait(
    orders: &PipeReader,
    conductor: Option<&Conductor>,
    end: Option<Instant>,
) -> io::Result<bool> {
    let deadline = conductor.and_then(Conductor::next_deadline);
    let left = deadline
        .into_iter()
        .chain(end)
        .min()
        .map(|deadline| deadline.saturating_duration_since(Instant::now()))
        .map(|left| Timespec::try_from(left).expect("a second fits"));

    let socket = conductor.map(|conductor| conductor.bus.watch());
    if matches!(socket, Some(None)) {
        // The bus is lost. Whoever listens to it next is told so.
        return Ok(false);
    }

    let mut sources = vec![];
    // At the end the pipe stays readable, which would never let anybody wait.
    if end.is_none() {
        sources.push(PollFd::new(orders, PollFlags::IN));
    }
    sources.extend(socket.flatten());
    match poll(&mut sources, left.as_ref()) {
        Ok(_) | Err(rustix::io::Errno::INTR) => {}
        Err(why) => return Err(why.into()),
    }
    Ok(end.is_none() && !sources[0].revents().is_empty())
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

/// Carries out orders until there can be no more. Players that are about to go on then get a
/// last moment to answer.
fn follow_orders(mut orders: PipeReader) -> io::Result<()> {
    let mut conductor: Option<Conductor> = None;
    let mut end: Option<Instant> = None;

    loop {
        if let Some(end) = end
            && (Instant::now() >= end
                || !conductor.as_ref().is_some_and(Conductor::is_resuming_any))
        {
            return Ok(());
        }
        let has_order = wait(&orders, conductor.as_ref(), end)?;

        if let Some(open) = &mut conductor {
            if open.hear().is_ok() {
                open.keep_time();
            } else {
                eprintln!("gruve-media: lost the players");
                conductor = None;
            }
        }

        if !has_order {
            continue;
        }
        let mut order = [0];
        if orders.read(&mut order)? == 0 {
            end = Some(Instant::now() + PATIENCE);
            continue;
        }

        conductor = conductor.or_else(connect);
        match (&mut conductor, order[0]) {
            (Some(conductor), PAUSE) => conductor.pause_all(),
            (Some(conductor), RESUME) => conductor.resume_all(),
            _ => {}
        }
    }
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
