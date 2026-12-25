//! Asks a decision model about what was said: is it complete, was it meant for the assistant,
//! and does it need a spoken answer? A second question is whether the person asked for a step
//! on their desktop.
//!
//! The answers are probabilities. What follows from them is decided elsewhere.

mod facts;
mod judge;
mod service;

pub use facts::{DeskStep, Earlier, Heard};
pub use gruve_openrouter::{Key, KeyUnavailable};
pub use judge::{Dictation, Judge, Unusable};
pub use service::Service;
