//! Lines for whoever runs the service.

use std::fmt::Display;
use std::io::{Write, stderr};

/// Unlike `eprintln!`, this does not panic when the line cannot be written. The log may well be
/// on the same full disk that it is about.
pub fn complain(about: &str, why: impl Display) {
    let _ = writeln!(stderr().lock(), "gruve-converse: {about}: {why}");
}
