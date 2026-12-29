//! The tally of preparing early: counts and milliseconds, to see whether it would help and whether it does.
//!
//! It holds no words and nothing of the canvas. What a viewport reports is taken apart into numbers here, and anything
//! else in a report is left unread.

// skeleton: part tally fills this file in, and then this goes.
#![allow(dead_code)]

use std::sync::Mutex;

use serde::Deserialize;

use super::early::{Eager, Verdict};

/// What stopped a burning fuse.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Stopped {
    /// The words were changed.
    Edit,
    Key,
    /// An input method was composing.
    Composition,
    /// The person turned to another surface.
    Tab,
    #[serde(other)]
    Other,
}

/// One run of dictated words.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
pub struct Burst {
    /// How many words it added.
    pub words: u32,
    /// Milliseconds since the burst before it. 0 for the first.
    pub gap: u32,
}

/// How the words of one request came, as its viewport reports when it sends them.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Timings {
    pub request: u64,
    #[serde(default)]
    pub bursts: Vec<Burst>,
    /// How long the last fuse was, in milliseconds. 0 if a key sent the words.
    #[serde(default)]
    pub fuse: u32,
    /// What stopped a burning fuse, each time that happened.
    #[serde(default)]
    pub stopped: Vec<Stopped>,
    /// How often a burst left the words before it as they were and only added to them.
    #[serde(default)]
    pub continued: u32,
}

#[derive(Default)]
pub struct Tally(Mutex<Counts>);

#[derive(Default)]
struct Counts {
    // skeleton (part tally)
}

impl Tally {
    /// A viewport's report about one request.
    pub fn timings(&self, timings: &Timings) {
        // skeleton (part tally)
        let _ = (timings, &self.0);
    }

    /// The words of a request have arrived, early or not. Times are counted from here.
    pub fn said(&self) {
        // skeleton (part tally)
    }

    /// A change was carried out. Only the first since `said` counts.
    pub fn changed(&self) {
        // skeleton (part tally)
    }

    /// A sentence of the answer is complete. Only the first since `said` counts.
    pub fn spoke(&self) {
        // skeleton (part tally)
    }

    /// An early turn was started.
    pub fn started(&self) {
        // skeleton (part tally)
    }

    /// An early turn was confirmed, or dropped and why.
    pub fn ended(&self, verdict: Verdict) {
        // skeleton (part tally)
        let _ = verdict;
    }

    /// Everything counted so far, as text for `GET /early`.
    pub fn report(&self, mode: Eager) -> String {
        // skeleton (part tally)
        format!("eager: {}\n", mode.name())
    }
}
