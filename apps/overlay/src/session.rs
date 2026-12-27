//! Adapt the shared session watcher to the overlay event loop.

use std::sync::mpsc::Sender;

use gruve_session::Screen;

use super::Happening;

pub fn watch(sender: Sender<Happening>) -> Option<bool> {
    gruve_session::watch(move |state| {
        sender
            .send(Happening::Locked(state != Screen::Available))
            .is_ok()
    })
    .ok()
    .map(|state| state != Screen::Available)
}
