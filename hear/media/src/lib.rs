//! Looks after the music and videos of the person while they talk to GRUVE.
//!
//! [`Media`] tells whether this computer plays sound that is not GRUVE's own.

mod playback;
mod steady;

use std::io;

use gruve_events::Event;

use playback::Playback;

/// Runs until it is dropped.
pub struct Media {
    _playback: Playback,
}

impl Media {
    /// `publish` receives `pc.audio`: once soon after the start, then with every change. It is
    /// called from another thread and must not wait.
    pub fn open(publish: impl Fn(Event) + Send + 'static) -> io::Result<Media> {
        Ok(Media {
            _playback: Playback::open(publish)?,
        })
    }
}
