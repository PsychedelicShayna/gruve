//! Carries out the exact steps of an order, such as "press left three times, wait a quarter of a
//! second, take a picture", in the window that was in front when the order began.
//!
//! The assistant decides which steps to request. The runner checks the target and stops
//! when the person takes over.

mod hands;
mod words;

pub use hands::{Ended, Hands, OpenDesk, WindowAtStart};
