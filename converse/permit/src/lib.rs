//! Decides how much permission a desk step needs.
//!
//! The assistant proposes steps: press a key, type a sentence, click. Whether that is allowed
//! is decided here, from the step and from what GRUVE itself knows about the window in front.
//! Nothing the assistant or a page says about a step is an input, so nothing they say can
//! make a step look harmless.

mod classify;
mod keys;
mod programs;

pub use classify::{Focus, Window, classify, settle};
