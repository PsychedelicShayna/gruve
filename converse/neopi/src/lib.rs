//! Talks to NeoPi, the program that runs the assistant.
//!
//! [`NeoPi`] is the process and its protocol: it starts the program, greets it, sends commands
//! and returns whole frames. It knows nothing about conversations, so any program can use it.
//! [`Assistant`] is the one that directs a hands-free conversation. It turns those frames into
//! GRUVE's events.

mod assistant;
mod conversation;
mod frames;
mod launch;
mod listener;
mod neopi;
mod problems;
mod stderr;

pub use assistant::{Assistant, Delivery};
pub use conversation::Conversation;
pub use launch::Launch;
pub use listener::Heard;
pub use neopi::NeoPi;
