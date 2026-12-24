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
mod earlier;
mod folders;
mod handle;
#[allow(dead_code, reason = "joined to the conversation in a later commit")]
mod hearing;
#[allow(dead_code, reason = "joined to the conversation in a later commit")]
mod listener;
mod listener_program;
#[allow(dead_code, reason = "joined to the conversation in a later commit")]
mod own_sounds;
#[allow(dead_code, reason = "joined to the conversation in a later commit")]
mod recordings;
mod service;
mod settings;
mod socket;
mod speaker;
mod status;
mod story;
mod stream;
mod timers;

pub use agent::Launcher;
pub use client::{Client, Next, read_line};
pub use conversation::Conversation;
pub use earlier::{EarlierOrder, read_earlier_orders};
pub use folders::Folders;
pub use handle::{Handle, NotKept, Subscription};
pub use listener::{Connector, ListenerLauncher, Program, Running, Stream};
pub use listener_program::launch_listener;
pub use service::{launch_neopi, run};
pub use socket::serve;
pub use speaker::Speaker;
pub use status::Status;
pub use story::Story;
