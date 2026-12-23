//! Runs a conversation with the assistant.
//!
//! [`Conversation`] is the loop in the middle. It numbers every event, writes it to the journal,
//! asks the machine what to do about it, and does that. [`Handle`] is how everyone else reaches
//! it, and [`serve`] offers the same over a socket.

mod agent;
mod clock;
mod complain;
mod conversation;
mod earlier;
mod folders;
mod handle;
mod socket;
mod speaker;
mod status;
mod stream;
mod timers;

pub use agent::Launcher;
pub use conversation::Conversation;
pub use earlier::{EarlierOrder, read_earlier_orders};
pub use folders::Folders;
pub use handle::{Handle, Subscription};
pub use socket::serve;
pub use speaker::Speaker;
pub use status::Status;
