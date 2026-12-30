//! Looks after the music and videos of the person while they talk to GRUVE.
//!
//! [`Media`] does two things that do not depend on each other. It tells whether this computer
//! plays sound that is not GRUVE's own, and it pauses the players that are playing and lets
//! exactly those go on afterwards.

mod bus;
mod meter;
mod phone;
pub use phone::PhoneRoute;
mod playback;
mod players;
mod steady;

use std::io;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use gruve_events::{Effect, Event};

use playback::Playback;
use players::Players;

/// Runs until it is dropped. That takes at most about a second if a player that is about to go
/// on hangs, and longer only if the bus itself accepts a connection and then does not answer.
pub struct Media {
    players: Players,
    _playback: Playback,
}

impl Media {
    /// `publish` receives `pc.audio`: once as soon as PipeWire was found, then with every change. It
    /// is called from another thread and must not wait.
    pub fn open(publish: impl Fn(Event) + Send + 'static) -> io::Result<Media> {
        Ok(Media {
            players: Players::open()?,
            _playback: Playback::open(publish, None, None)?,
        })
    }

    /// For hands-free control, allow a paused browser to keep its stream
    /// open. Check only for exact digital silence while the desktop is active.
    pub fn for_wake(
        publish: impl Fn(Event) + Send + 'static,
        active: Arc<AtomicBool>,
    ) -> io::Result<Media> {
        Self::with_phone(publish, active, None)
    }

    /// Also verify whether the local listener is recording from Voice Portal.
    pub fn with_phone(
        publish: impl Fn(Event) + Send + 'static,
        active: Arc<AtomicBool>,
        phone: Option<PhoneRoute>,
    ) -> io::Result<Media> {
        Ok(Media {
            players: Players::open()?,
            _playback: Playback::open(publish, Some(active), phone)?,
        })
    }

    /// Carries out `PauseMedia` and `ResumeMedia`, and ignores every other effect. It returns at
    /// once; a player that hangs holds up nobody.
    pub fn carry_out(&self, effect: &Effect) {
        match effect {
            Effect::PauseMedia => self.players.pause(),
            Effect::ResumeMedia => self.players.resume(),
            _ => {}
        }
    }
}
