//! Runs a conversation with the assistant.
//!
//! [`Conversation`] is the loop in the middle. It numbers every event, writes it to the journal,
//! asks the machine what to do about it, and does that. [`Handle`] is how everyone else reaches
//! it, and [`serve`] offers the same over a socket.

mod agent;
mod client;
mod clock;
mod complain;
mod conversation;
mod conversations;
mod dictation;
mod earlier;
mod earlier_life;
mod folders;
mod handle;
mod hearing;
mod listener;
mod listener_program;
mod live;
mod own_sounds;
mod pc_sound;
mod players;
mod programs;
mod recordings;
mod repairs;
mod service;
mod settings;
mod socket;
mod speaker;
mod status;
mod story;
mod stream;
mod timers;
mod wake;
mod work;

pub use agent::Launcher;
pub use client::{Client, Next, read_line};
pub use conversation::{Change, Conversation};
pub use conversations::{Conversations, Listed, ListedSession};
pub use earlier::{EarlierOrder, read_earlier_orders};
pub use folders::Folders;
pub use handle::{Handle, NotKept, Subscription};
pub use listener::{Connector, ListenerLauncher, Program, Running, Stream};
pub use listener_program::launch_listener;
pub use live::{LiveCommand, LiveStatus};
pub use players::{FollowPlayers, Players, TellSound, follow_players};
pub use repairs::{Repairer, repair_with};
pub use service::{launch_neopi, run, run_with_tools};
pub use socket::serve;
pub use speaker::Speaker;
pub use status::Status;
pub use story::Story;
pub use wake::check::{check_wake, dictate};
pub use work::{Helpers, ScoutLauncher, Tell, Worker, launch_scouts};
