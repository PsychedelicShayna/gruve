//! Talks to NeoPi, the program that runs the assistant.
//!
//! [`NeoPi`] is the process and its protocol: it starts the program, greets it, sends commands
//! and returns whole frames. It knows nothing about conversations, so any program can use it.

mod conversation;
mod frames;
mod launch;
mod neopi;
mod stderr;

pub use conversation::Conversation;
pub use launch::Launch;
pub use neopi::NeoPi;
