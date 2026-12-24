//! Sends questions to a model at OpenRouter, with the key that the person has stored for it.
//!
//! What is asked and what the answer means belongs to the caller.

mod connection;
mod key;
#[cfg(feature = "stand-in")]
pub mod stand_in;

pub use connection::Connection;
pub use key::{Key, KeyUnavailable};
