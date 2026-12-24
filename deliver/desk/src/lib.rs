//! Acts in the window in front of the person: presses keys, types, clicks and takes pictures.
//!
//! This is the only part of the assistant that touches the desktop. It performs a series of
//! steps with exact timing in one window, the *aim*, and gives up as soon as that window is no
//! longer in front, the person uses the keyboard or the mouse, or somebody sets the stop flag.
//!
//! It does not judge whether a step is allowed. That is decided before, in `gruve-permit`.

mod aim;
mod capture;
mod encode;
mod foreign;
mod keyboard;
mod plan;
mod series;
mod server;
mod terminal;
mod watch;
mod x11;

use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use gruve_events::Step;

pub use x11::X11Desk;

pub trait Desk {
    /// The window in front, or `None` if there is none.
    fn aim(&self) -> Option<Aim>;

    /// Whether `steps` can be performed at all, as far as that is known before the first press.
    fn check(&self, steps: &[Step]) -> Result<(), DeskStop>;

    /// Performs `steps` in the aimed window. It never brings that window to the front.
    fn run(
        &mut self,
        aim: &Aim,
        steps: &[Step],
        stop: &AtomicBool,
    ) -> Result<Vec<Picture>, DeskStop>;
}

/// A window, and what is known about it. Everything describes the moment it was looked at;
/// a password prompt can appear in a terminal later. The names and the title are what others
/// chose, as one line of at most 120 characters.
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
    /// A shell or another text program runs inside, or this could not be found out.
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

/// The aimed window at one moment.
#[derive(Clone, Debug)]
pub struct Picture {
    /// The full picture on disk.
    pub png: PathBuf,
    /// A copy for the model, at most 700 kB.
    pub jpeg: Vec<u8>,
    /// Size of the window. Clicks are counted in these pixels.
    pub width: u32,
    pub height: u32,
    /// How many window pixels one pixel of the JPEG stands for, in each direction.
    pub jpeg_shrunk: u32,
    /// False if something covered part of the window, part of it was off the screen, or the
    /// window has holes. Those parts are grey.
    pub complete: bool,
}

/// Why a series ended early. `done` counts the presses made before: keys, typed characters,
/// clicks and turns of the wheel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeskStop {
    /// Keys might no longer go to the aimed window: another one is in front, or a menu, a lock
    /// screen or a game holds the keyboard or the mouse.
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
    std::io::Error,
    image::ImageError,
    x11rb::errors::ConnectError,
    x11rb::errors::ConnectionError,
    x11rb::errors::ReplyError,
    x11rb::errors::ReplyOrIdError
);
