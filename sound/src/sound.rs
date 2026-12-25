//! The way for the rest of GRUVE to make itself heard.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, Weak};

use anyhow::Result;
use gruve_events::{Cue, SpeechId};
use rtrb::Producer;

use crate::level::decibels_to_gain;
use crate::mixer::{MOST_SPEECHES, Mixer, Order, Played};
use crate::resample::USUAL_RATES;
use crate::speaker::Speaker;
use crate::speech::{FadeRequest, SpeechFeed};
use crate::{Pack, SAMPLE_RATE, Tape};

/// Everyone who wants to know when something has really been heard.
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

/// Plays cues one after another, engine cues first, and speech. Closing it cuts off what still
/// plays.
pub struct Sound {
    orders: Mutex<Producer<Order>>,
    listeners: Listeners,
    /// Every speech holds a clone until its memory is freed.
    places: Arc<()>,
    /// For each speech that is not over.
    fades: Mutex<Vec<(SpeechId, FadeRequest)>>,
    mixer_lifetime: Weak<()>,
    speaker: Option<Speaker>,
}

impl Sound {
    pub fn open(pack: &Pack, output: Output) -> Result<Sound> {
        let (mixer, orders, reports) = Mixer::new(pack);
        let mixer_lifetime = mixer.lifetime();
        let listeners = Listeners::default();
        let speaker = match output {
            Output::Speaker => Some(Speaker::open(mixer, reports, listeners.clone())?),
            Output::Memory(tape) => {
                tape.insert(mixer, reports, listeners.clone());
                None
            }
        };
        Ok(Sound {
            orders: Mutex::new(orders),
            listeners,
            places: Arc::new(()),
            fades: Mutex::default(),
            mixer_lifetime,
            speaker,
        })
    }

    fn send(orders: &mut Producer<Order>, order: Order) {
        // The last place is kept for "stop". It is needed only if the speaker takes nothing.
        if orders.slots() > 1 {
            let _ = orders.push(order);
        }
    }

    /// Queues a cue. `trim_db` is added to its own level.
    ///
    /// `asked_by` comes back in [`Played`]. In GRUVE it is the number of the event that asked
    /// for the cue. Without a listener it does not matter.
    pub fn cue(&self, cue: Cue, trim_db: i8, asked_by: u64) {
        let gain = decibels_to_gain(f64::from(trim_db));
        let order = Order::Play {
            cue,
            gain,
            asked_by,
        };
        Sound::send(&mut self.orders.lock().unwrap(), order);
    }

    /// Silences everything, forgets what waits, and plays the sound for "stopped".
    pub fn stop(&self, asked_by: u64) {
        // Full only if another "stop" is still waiting there.
        let _ = self.orders.lock().unwrap().push(Order::Stop { asked_by });
    }

    /// Begins a speech. `rate` is the sample rate of what will be pushed into the feed. It is
    /// heard as soon as something arrives and no cue plays or waits. If eight others are not yet
    /// over, nobody will hear it, and the feed says so at the first push.
    ///
    /// # Panics
    ///
    /// If `rate` is not between 8,000 and 192,000.
    pub fn speech(&self, id: SpeechId, rate: u32) -> SpeechFeed {
        assert!(USUAL_RATES.contains(&rate), "unusual sample rate: {rate}");
        let places = self.places.clone();
        let (feed, speaking) = SpeechFeed::new(id, rate, places, self.mixer_lifetime.clone());
        let mut orders = self.orders.lock().unwrap();
        // This one and `self.places` count as well.
        let is_admitted = Arc::strong_count(&self.places) <= MOST_SPEECHES + 1;
        if is_admitted {
            let mut fades = self.fades.lock().unwrap();
            fades.retain(|(_, fade)| !fade.is_too_late());
            fades.push((id, speaking.fade_request()));
            Sound::send(&mut orders, Order::Speak(speaking));
        }
        feed
    }

    /// Ends one speech early, for example because a newer answer takes its place. A cue that is
    /// asked for afterwards waits for the end of the fade. This also arrives while the speaker takes
    /// nothing.
    pub fn fade_speech(&self, id: SpeechId, ms: u16) {
        let length = u64::from(ms) * u64::from(SAMPLE_RATE) / 1000;
        let fades = self.fades.lock().unwrap();
        let of_speech = fades.iter().filter(|(speech, _)| *speech == id);
        of_speech.for_each(|(_, fade)| fade.send(length));
    }

    /// Reports each cue and each speech once it has been heard to its end. What is stopped is
    /// not reported.
    pub fn events(&self) -> Receiver<Played> {
        self.listeners.add()
    }

    /// False once the speaker is lost, for example because PipeWire was restarted.
    pub fn is_open(&self) -> bool {
        self.speaker.as_ref().is_none_or(Speaker::is_open)
    }
}
