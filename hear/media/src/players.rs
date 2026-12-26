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
    /// You are late. Did you pause, or go on?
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
///
/// A player may ignore an order for what it does already, although it is about to change. So it
/// gets no new order before it has carried out the last one, or has had a second for it.
#[derive(Clone, Copy)]
enum Hold {
    /// Told to pause, but it has not said that it did. The time counts anew from its answer to
    /// the order, because one that froze has only begun then.
    Pausing { since: Instant },
    /// It took too long to pause, and is being asked whether it did.
    LateToPause,
    /// It is paused, but it said so late or only when asked. So it may not know of the order yet,
    /// or it may not tell when it plays again. It is asked once more before it goes on.
    SeenPaused,
    /// It said that it is paused, so it will also say when that changes.
    Paused,
    /// Told to go on, but it has not said that it did. The time counts as for a pause.
    Resuming { since: Instant },
    /// It took too long to go on while it should pause again, and is being asked what it does.
    LateToPlay,
    /// The person has started or stopped it since. It stays theirs until the next resume.
    TakenOver,
}

/// Conversation with the players over one connection to the bus.
struct Conductor {
    bus: Bus,
    asked: HashMap<u32, Asked>,
    holds: HashMap<String, Hold>,
    /// Whether the last order was to go on. Every held player is to end that way.
    goes_on: bool,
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
        if !self.goes_on {
            self.holds.insert(player.to_owned(), Hold::TakenOver);
        }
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

    fn resume_player(&mut self, player: &str) {
        self.forget_questions(player);
        let hold = Hold::Resuming {
            since: Instant::now(),
        };
        self.holds.insert(player.to_owned(), hold);
        let call = self.bus.play(player);
        self.expect(call, Question::Play, player);
    }

    fn pause_all(&mut self) {
        self.goes_on = false;
        self.asked
            .retain(|_, asked| !matches!(asked.question, Question::StateToResume));

        let call = self.bus.ask_names();
        self.expect(call, Question::Names, "");
    }

    fn resume_all(&mut self) {
        self.goes_on = true;
        // Whoever has not been paused by now plays on.
        self.asked
            .retain(|_, asked| !matches!(asked.question, Question::Names | Question::StateToPause));

        for (player, hold) in self.holds.clone() {
            match hold {
                Hold::Paused => self.resume_player(&player),
                Hold::Pausing { .. } | Hold::LateToPause | Hold::SeenPaused | Hold::LateToPlay => {
                    let call = self.bus.ask_state(&player);
                    self.expect(call, Question::StateToResume, &player);
                }
                Hold::Resuming { .. } => {}
                Hold::TakenOver => drop(self.holds.remove(&player)),
            }
        }
    }

    /// It has taken the order, so what it announces soon is GRUVE's doing.
    fn note_order_taken(&mut self, player: &str) {
        let Some(hold) = self.holds.get_mut(player) else {
            return;
        };
        let since = Instant::now();
        *hold = match *hold {
            Hold::Pausing { .. } | Hold::LateToPause => Hold::Pausing { since },
            Hold::Resuming { .. } | Hold::LateToPlay => Hold::Resuming { since },
            other => other,
        };
        self.asked.retain(|_, asked| {
            asked.player != player || !matches!(asked.question, Question::StateToConfirm)
        });
    }

    /// Decides about a player that said what it does when it was asked whether to pause it.
    fn note_state_to_pause(&mut self, player: &str, state: PlayerState) {
        match self.holds.get(player) {
            // It has yet to carry out the last order. If that is to pause, nothing is left to do.
            Some(Hold::Pausing { .. }) => {}
            // Asked this time, so it may be one that says nothing by itself.
            Some(Hold::Paused) if state == PlayerState::Paused => {
                self.holds.insert(player.to_owned(), Hold::SeenPaused);
            }
            // It was paused already, so if it plays, the person has started it since.
            Some(Hold::SeenPaused | Hold::Paused | Hold::TakenOver) => {
                self.note_state(player, state);
            }
            _ if state == PlayerState::Playing => self.pause_player(player),
            _ => {}
        }
    }

    fn note_state_when_late(&mut self, player: &str, state: Option<PlayerState>) {
        match (self.holds.get(player), state) {
            (_, Some(PlayerState::Paused)) if self.goes_on => self.resume_player(player),
            (_, Some(PlayerState::Paused)) => {
                self.holds.insert(player.to_owned(), Hold::SeenPaused);
            }
            (Some(Hold::LateToPlay), Some(PlayerState::Playing)) if !self.goes_on => {
                self.pause_player(player);
            }
            // If it pauses after all, that is not GRUVE's doing.
            _ => self.let_go(player),
        }
    }

    fn note_state_to_resume(&mut self, player: &str, state: Option<PlayerState>) {
        match (self.holds.get(player), state) {
            (_, Some(PlayerState::Paused)) => self.resume_player(player),
            // It has not got round to pausing yet, or cannot say. It goes on once it has paused.
            (Some(Hold::Pausing { .. }), Some(PlayerState::Playing) | None) => {}
            _ => self.let_go(player),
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
                if let Some(state) = state {
                    self.note_state_to_pause(&player, state);
                }
            }
            (Question::StateToConfirm, _) => self.note_state_when_late(&asked.player, state),
            (Question::StateToResume, _) => self.note_state_to_resume(&asked.player, state),
            (Question::Pause | Question::Play, Some(_)) => self.note_order_taken(&asked.player),
            (Question::Pause | Question::Play, None) => self.let_go(&asked.player),
            (Question::Names | Question::StateToPause, None) => {}
        }
    }

    fn note_state(&mut self, player: &str, state: PlayerState) {
        let Some(hold) = self.holds.get_mut(player) else {
            return;
        };
        match (*hold, state) {
            (Hold::Pausing { .. } | Hold::SeenPaused, PlayerState::Paused) if self.goes_on => {
                self.resume_player(player);
            }
            (Hold::Pausing { .. }, PlayerState::Paused) => *hold = Hold::Paused,
            (Hold::LateToPause, PlayerState::Paused) => {
                *hold = Hold::SeenPaused;
                if self.goes_on {
                    let call = self.bus.ask_state(player);
                    self.expect(call, Question::StateToResume, player);
                }
            }
            (Hold::Resuming { .. } | Hold::LateToPlay, PlayerState::Playing) if !self.goes_on => {
                self.pause_player(player);
            }
            // Said before it did what it was told, or nothing new.
            (Hold::Pausing { .. } | Hold::LateToPause, PlayerState::Playing)
            | (
                Hold::SeenPaused | Hold::Paused | Hold::Resuming { .. } | Hold::LateToPlay,
                PlayerState::Paused,
            )
            | (Hold::TakenOver, _) => {}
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
            let late = match hold {
                Hold::Pausing { since } if !is_recent(since) => Hold::LateToPause,
                Hold::Resuming { since } if !is_recent(since) => Hold::LateToPlay,
                _ => continue,
            };
            if self.goes_on && matches!(late, Hold::LateToPlay) {
                // It has had its chance.
                self.let_go(&player);
                continue;
            }
            self.holds.insert(player.clone(), late);
            let call = self.bus.ask_state(&player);
            self.expect(call, Question::StateToConfirm, &player);
        }
    }

    fn next_deadline(&self) -> Option<Instant> {
        let answers = self.asked.values().filter_map(|asked| asked.until);
        let holds = self.holds.values().filter_map(|hold| match hold {
            Hold::Pausing { since } | Hold::Resuming { since } => Some(*since + PATIENCE),
            _ => None,
        });
        answers.chain(holds).min()
    }

    /// Is there a player that is to go on, but has not been told yet?
    fn is_resuming(&self) -> bool {
        let mut holds = self.holds.values();
        self.goes_on && holds.any(|hold| !matches!(hold, Hold::Resuming { .. }))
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
            goes_on: false,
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
            && (Instant::now() >= end || !conductor.as_ref().is_some_and(Conductor::is_resuming))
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

        if order[0] == PAUSE {
            // Without it nobody was told to pause, so nobody has to go on.
            conductor = conductor.or_else(connect);
        }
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
