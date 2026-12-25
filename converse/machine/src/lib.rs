//! Decides what happens next in a conversation.
//!
//! [`Machine::step`] takes one event and returns what to do about it. It has no clock, no
//! microphone, no network and no speaker, so the same events always give the same effects,
//! and a test can play ten minutes of conversation in no time.
//!
//! The rules are tables with numbered rows, such as T9 or U22. The code names the row it
//! carries out, and every trace in `bench/converse/traces` names the rows it goes through.
//!
//! Each part of the conversation has its own file: the order while it is spoken and afterwards,
//! what the assistant is sent, its turn and its reports. Orders are typed, or spoken after
//! pressing the talk key. The assistant can send workers and read texts aloud, and a step on the
//! desktop can ask for the person's word. Waking up by voice comes later.

// The tests in here use the player of the other tests, which knows the crate by its name.
#[cfg(test)]
extern crate self as gruve_machine;
#[cfg(test)]
#[path = "../tests/player/mod.rs"]
mod player;

mod asks;
mod attempts;
mod capture;
mod ear;
mod limits;
mod machine;
mod moments;
mod mouth;
mod notices;
mod phrases;
mod places;
mod prompts;
mod repeated;
mod reports;
mod restart;
mod restore;
mod run;
mod settle;
mod timers;
mod turn;
mod utterance;
mod workers;

pub use limits::Limits;
pub use machine::Machine;
