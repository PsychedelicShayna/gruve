//! Speaks MPRIS, the language of media players on D-Bus.
//!
//! Players also tell what they play. That is nobody's business here, so nothing reads it.

use std::os::fd::BorrowedFd;
use std::time::Duration;

use dbus::arg::{ArgType, Iter};
use dbus::channel::{BusType, Channel};
use dbus::{Message, MessageType};
use rustix::event::{PollFd, PollFlags};

const PLAYER_NAMES: &str = "org.mpris.MediaPlayer2.";
/// Stands for whichever player was used last, so what it is told could reach another one.
const STAND_IN_FOR_OTHERS: &str = "org.mpris.MediaPlayer2.playerctld";
const PLAYER_PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const DAEMON: &str = "org.freedesktop.DBus";
const DAEMON_PATH: &str = "/org/freedesktop/DBus";
const STATE: &str = "PlaybackStatus";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerState {
    Playing,
    Paused,
    /// Stopped, or something that no player should say.
    Other,
}

/// Something that came over the bus.
pub enum Heard {
    /// The answer to the call with this number. It is empty if the call failed.
    Answer {
        call: u32,
        message: Option<Message>,
    },
    StateChanged {
        player: String,
        state: PlayerState,
    },
}

pub struct Lost;

pub struct Bus {
    channel: Channel,
}

fn read_state(name: &str) -> PlayerState {
    match name {
        "Playing" => PlayerState::Playing,
        "Paused" => PlayerState::Paused,
        _ => PlayerState::Other,
    }
}

fn read_variant(iter: &mut Iter) -> Option<PlayerState> {
    let mut value = iter.recurse(ArgType::Variant)?;
    value.get::<&str>().map(read_state)
}

/// The state in the answer to [`Bus::ask_state`].
pub fn read_state_answer(message: &Message) -> Option<PlayerState> {
    read_variant(&mut message.iter_init())
}

/// The players in the answer to [`Bus::ask_names`].
pub fn read_player_names(message: &Message) -> Vec<String> {
    let names: Vec<String> = message.get1().unwrap_or_default();
    names
        .into_iter()
        .filter(|name| name.starts_with(PLAYER_NAMES) && name != STAND_IN_FOR_OTHERS)
        .collect()
}

/// Looks only for the state among everything that changed, and steps over the rest unread.
fn find_changed_state(message: &Message) -> Option<PlayerState> {
    let mut arguments = message.iter_init();
    if arguments.read::<&str>().ok()? != PLAYER {
        return None;
    }

    let mut changes = arguments.recurse(ArgType::Array)?;
    while let Some(mut change) = changes.recurse(ArgType::DictEntry) {
        if change.read::<&str>().ok()? == STATE {
            return read_variant(&mut change);
        }
        changes.next();
    }
    None
}

fn read_message(message: Message) -> Option<Heard> {
    match message.msg_type() {
        MessageType::MethodReturn => Some(Heard::Answer {
            call: message.get_reply_serial()?,
            message: Some(message),
        }),
        MessageType::Error => Some(Heard::Answer {
            call: message.get_reply_serial()?,
            message: None,
        }),
        MessageType::Signal => Some(Heard::StateChanged {
            state: find_changed_state(&message)?,
            player: message.sender()?.to_string(),
        }),
        MessageType::MethodCall => None,
    }
}

/// Matches the changes of one player, so that the bus does not send those of others.
fn describe_changes(player: &str) -> String {
    format!(
        "type='signal',sender='{player}',path='{PLAYER_PATH}',interface='{PROPERTIES}',\
         member='PropertiesChanged',arg0='{PLAYER}'"
    )
}

impl Bus {
    /// Connects to the bus of the person's session.
    pub fn connect() -> Result<Bus, dbus::Error> {
        let mut channel = Channel::get_private(BusType::Session)?;
        channel.set_watch_enabled(true);
        Ok(Bus { channel })
    }

    /// What to wait for: the next message, and room for what could not be sent yet. There is
    /// nothing to wait for once the connection is lost.
    pub fn watch(&self) -> Option<PollFd<'_>> {
        if !self.channel.is_connected() {
            return None;
        }
        let watch = self.channel.watch();
        let mut flags = PollFlags::IN;
        flags.set(PollFlags::OUT, watch.write);
        // SAFETY: the channel is connected, and closes its socket only when it is used again,
        // which this thread does not do while it waits.
        let socket = unsafe { BorrowedFd::borrow_raw(watch.fd) };
        Some(PollFd::from_borrowed_fd(socket, flags))
    }

    /// Everything that has arrived. It does not wait.
    pub fn hear(&self) -> Result<Vec<Heard>, Lost> {
        let is_connected = self.channel.read_write(Some(Duration::ZERO)).is_ok();
        let messages = std::iter::from_fn(|| self.channel.pop_message());
        let heard = messages.filter_map(read_message).collect();
        is_connected.then_some(heard).ok_or(Lost)
    }

    fn send(&self, message: Message) -> u32 {
        self.channel
            .send(message)
            .expect("D-Bus only refuses a message when there is no memory left")
    }

    /// Returns the number of the call, which the answer repeats.
    fn call_player(&self, player: &str, method: &str) -> u32 {
        self.send(Message::call_with_args(
            player,
            PLAYER_PATH,
            PLAYER,
            method,
            (),
        ))
    }

    pub fn ask_names(&self) -> u32 {
        self.send(Message::call_with_args(
            DAEMON,
            DAEMON_PATH,
            DAEMON,
            "ListNames",
            (),
        ))
    }

    pub fn ask_state(&self, player: &str) -> u32 {
        let mut question =
            Message::call_with_args(player, PLAYER_PATH, PROPERTIES, "Get", (PLAYER, STATE));
        // A player that has just quit must not be started again by being asked.
        question.set_auto_start(false);
        self.send(question)
    }

    pub fn pause(&self, player: &str) -> u32 {
        self.call_player(player, "Pause")
    }

    pub fn play(&self, player: &str) -> u32 {
        self.call_player(player, "Play")
    }

    fn change_match(&self, method: &str, player: &str) {
        let rule = describe_changes(player);
        let mut request =
            Message::call_with_args(DAEMON, DAEMON_PATH, DAEMON, method, (rule.as_str(),));
        request.set_no_reply(true);
        self.send(request);
    }

    pub fn follow(&self, player: &str) {
        self.change_match("AddMatch", player);
    }

    pub fn unfollow(&self, player: &str) {
        self.change_match("RemoveMatch", player);
    }
}
