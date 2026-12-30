//! The music and videos of this PC: whether they can be heard, and that they pause while somebody
//! speaks.

use std::io;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use gruve_events::{Effect, Event};
use gruve_media::Media;
use tokio::sync::mpsc;

use crate::clock::Clock;
use crate::complain::complain;
use crate::handle::{Arrived, Input};

/// Carries out `PauseMedia` and `ResumeMedia`, at once and without waiting for anybody.
pub trait Players: Send {
    fn carry_out(&self, effect: &Effect);
}

impl Players for Media {
    fn carry_out(&self, effect: &Effect) {
        Media::carry_out(self, effect);
    }
}

/// They are only listened to.
struct Untouched(#[expect(dead_code, reason = "it tells until it is dropped")] Box<dyn Players>);

impl Players for Untouched {
    fn carry_out(&self, _: &Effect) {}
}

/// Takes `pc.audio`, and must not wait.
pub type TellSound = Box<dyn Fn(Event) + Send>;
/// Begins to follow the players, and tells the given function about `pc.audio`.
pub type FollowPlayers = Box<dyn FnOnce(TellSound) -> io::Result<Box<dyn Players>> + Send>;

fn guard(players: Box<dyn Players>, may_pause: bool) -> Box<dyn Players> {
    match may_pause {
        true => players,
        false => Box::new(Untouched(players)),
    }
}

pub fn follow_players(may_pause: bool) -> FollowPlayers {
    Box::new(move |tell| Ok(guard(Box::new(Media::open(tell)?), may_pause)))
}

pub(crate) fn for_wake(
    may_pause: bool,
    active: Arc<AtomicBool>,
    phone: Option<gruve_media::PhoneRoute>,
) -> FollowPlayers {
    Box::new(move |tell| {
        Ok(guard(
            Box::new(Media::with_phone(tell, active, phone)?),
            may_pause,
        ))
    })
}

/// Nothing if there is nobody to follow. Then nobody knows whether this PC plays something.
pub fn begin(
    follow: Option<FollowPlayers>,
    inputs: mpsc::WeakUnboundedSender<Arrived>,
    clock: Clock,
) -> Option<Box<dyn Players>> {
    let tell = move |event| {
        let Event::PcAudio { playing } = event else {
            return;
        };
        if let Some(inputs) = inputs.upgrade() {
            let (input, at_ms) = (Input::PcAudio { playing }, clock.now_ms());
            // If this fails, the conversation has ended.
            let _ = inputs.send(Arrived { input, at_ms });
        }
    };
    let begun = follow?(Box::new(tell));
    begun.map_err(|why| complain("music and videos", why)).ok()
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    struct Played(Arc<Mutex<Vec<Effect>>>);

    impl Players for Played {
        fn carry_out(&self, effect: &Effect) {
            self.0.lock().unwrap().push(effect.clone());
        }
    }

    #[test]
    fn players_that_must_not_pause_hear_nothing_of_it() {
        for may_pause in [true, false] {
            let orders = Arc::default();
            let players = guard(Box::new(Played(Arc::clone(&orders))), may_pause);
            players.carry_out(&Effect::PauseMedia);
            assert_eq!(orders.lock().unwrap().len(), usize::from(may_pause));
        }
    }
}
