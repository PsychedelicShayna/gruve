//! Decides what happens next in a conversation.
//!
//! [`Machine::step`] takes one event and returns what to do about it. It has no clock, no
//! microphone, no network and no speaker, so the same events always give the same effects,
//! and a test can play ten minutes of conversation in no time.
//!
//! The rules are tables with numbered rows, such as T9 or U22. The code names the row it
//! carries out, and every trace in `bench/converse/traces` names the rows it goes through.
//!
//! Each part of the conversation has its own file: the utterance, the assistant's turn, the
//! mouth and the ear. So far orders are typed, and the ear is always off.

mod asks;
mod ear;
mod limits;
mod machine;
mod mouth;
mod notices;
mod phrases;
mod prompts;
mod reports;
mod restart;
mod run;
mod timers;
mod turn;
mod utterance;
mod workers;

pub use limits::Limits;
pub use machine::Machine;
