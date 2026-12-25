//! The workers that the assistant gives jobs to. So far there is one kind: the scout, which looks
//! things up on the Internet.

mod rules;
mod scout;
mod talk;

pub use scout::{Scout, Setup};
pub use talk::{Job, News};
