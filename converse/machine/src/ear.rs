//! Whether GRUVE listens. So far it never does: orders are typed, and the ear is always off.

use gruve_events::{Cue, EarState, Window};

use crate::Machine;

impl Machine {
    pub(crate) fn ear_state(&self) -> EarState {
        EarState::Off
    }

    /// Asks for a period in which speech counts without a wake phrase, and plays the sound that
    /// announces it. An ear that is off opens none, but the sound still tells where things
    /// stand (E26).
    pub(crate) fn open_window(&mut self, _window: Window, announcement: Option<Cue>) {
        if let Some(cue) = announcement {
            self.play(cue);
        }

        if !self.is_speaking() {
            self.resume_media();
        }
    }
}
