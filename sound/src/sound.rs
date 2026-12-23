//! The way for the rest of GRUVE to make itself heard.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use gruve_events::Cue;
use rtrb::Producer;

use crate::level::decibels_to_gain;
use crate::mixer::{Mixer, Order, Played};
use crate::speaker::Speaker;
use crate::{Pack, Tape};

/// Everyone who wants to know when a cue has really been heard.
#[derive(Clone, Default)]
pub(crate) struct Listeners(Arc<Mutex<Vec<Sender<Played>>>>);

impl Listeners {
    pub(crate) fn add(&self) -> Receiver<Played> {
        let (sender, receiver) = channel();
        self.0.lock().unwrap().push(sender);
        receiver
    }

    pub(crate) fn tell(&self, played: Played) {
        self.0
            .lock()
            .unwrap()
            .retain(|listener| listener.send(played).is_ok());
    }
}

pub enum Output {
    /// The default output of this computer, through PipeWire.
    Speaker,
    Memory(Tape),
}

/// Plays cues one after another, engine cues first. Closing it cuts off what still plays.
pub struct Sound {
    orders: Mutex<Producer<Order>>,
    listeners: Listeners,
    speaker: Option<Speaker>,
}

impl Sound {
    pub fn open(pack: &Pack, output: Output) -> Result<Sound> {
        let (mixer, orders, played) = Mixer::new(pack);
        let listeners = Listeners::default();
        let speaker = match output {
            Output::Speaker => Some(Speaker::open(mixer, played, listeners.clone())?),
            Output::Memory(tape) => {
                tape.insert(mixer, played, listeners.clone());
                None
            }
        };
        Ok(Sound {
            orders: Mutex::new(orders),
            listeners,
            speaker,
        })
    }

    /// Queues a cue. `trim_db` is added to its own level.
    ///
    /// `asked_by` comes back in [`Played`]. In GRUVE it is the number of the event that asked
    /// for the cue. Without a listener it does not matter.
    pub fn cue(&self, cue: Cue, trim_db: i8, asked_by: u64) {
        let gain = decibels_to_gain(f64::from(trim_db));
        let mut orders = self.orders.lock().unwrap();
        // The last place is kept for "stop". It is needed only if the speaker takes nothing.
        if orders.slots() > 1 {
            let _ = orders.push(Order::Play {
                cue,
                gain,
                asked_by,
            });
        }
    }

    /// Silences everything, forgets what waits, and plays the sound for "stopped".
    pub fn stop(&self, asked_by: u64) {
        // Full only if another "stop" is still waiting there.
        let _ = self.orders.lock().unwrap().push(Order::Stop { asked_by });
    }

    /// Reports each cue once it has been heard to its end. A cue that is stopped is not reported.
    pub fn events(&self) -> Receiver<Played> {
        self.listeners.add()
    }

    /// False once the speaker is lost, for example because PipeWire was restarted.
    pub fn is_open(&self) -> bool {
        self.speaker.as_ref().is_none_or(Speaker::is_open)
    }
}
