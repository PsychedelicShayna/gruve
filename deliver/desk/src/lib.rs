//! Acts in the window in front of the person. This is the only part of GRUVE that touches the
//! desktop. So far it only tells which window is in front, and what is known about it.

mod aim;
mod terminal;
mod x11;

use std::fmt;

pub use x11::X11Desk;

pub trait Desk {
    /// The window in front, or `None` if there is none.
    fn aim(&self) -> Option<Aim>;
}

/// A window, and what is known about it. Everything describes the moment it was looked at;
/// a password prompt can appear in a terminal later.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Aim {
    pub window: u32,
    /// The process that owns the window, as the X server knows it.
    pub process: Option<u32>,
    /// The name of that process. Empty if it is not known.
    pub program: String,
    /// Empty if the window has none.
    pub class: String,
    pub title: String,
    pub area: Area,
    /// A shell or another text program runs inside.
    pub runs_terminal: bool,
    /// One of them is reading something without showing it.
    pub asks_password: bool,
}

/// A rectangle on the screen, in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Why a series ended early. `done` counts the presses made before: keys, typed characters,
/// clicks and turns of the wheel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeskStop {
    /// Keys would no longer go to the aimed window: another one is in front, or a menu or a
    /// lock screen holds the keyboard.
    FocusChanged {
        done: u16,
    },
    /// The person used the keyboard or the mouse. Other programs that press keys count too.
    PersonActed {
        done: u16,
    },
    Stopped {
        done: u16,
    },
    /// The series asks for something this desk does not do.
    Refused(String),
    Failed(String),
}

impl fmt::Display for DeskStop {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        match self {
            DeskStop::FocusChanged { done } => {
                write!(
                    formatter,
                    "another window took the keyboard after {done} presses"
                )
            }
            DeskStop::PersonActed { done } => {
                write!(formatter, "the person took over after {done} presses")
            }
            DeskStop::Stopped { done } => write!(formatter, "stopped after {done} presses"),
            DeskStop::Refused(why) | DeskStop::Failed(why) => formatter.write_str(why),
        }
    }
}

impl std::error::Error for DeskStop {}

/// Every other error means that the display or the disk did not do its part.
macro_rules! counts_as_failed {
    ($($error:ty),*) => {
        $(impl From<$error> for DeskStop {
            fn from(error: $error) -> DeskStop {
                DeskStop::Failed(error.to_string())
            }
        })*
    };
}

counts_as_failed!(
    x11rb::errors::ConnectError,
    x11rb::errors::ConnectionError,
    x11rb::errors::ReplyError,
    x11rb::errors::ReplyOrIdError
);
