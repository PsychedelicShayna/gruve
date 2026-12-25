//! Carries out the exact steps of an order, such as "press left three times, wait a quarter of a
//! second, take a picture", in the window that was in front when the order began.
//!
//! No model waits between the steps. What needs the person's permission is declined for now,
//! because nothing can ask for it yet.

mod hands;
mod words;

pub use hands::{Ended, Hands, OpenDesk};
