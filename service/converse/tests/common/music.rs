//! Music on this PC that is only played.

use std::sync::{Arc, Mutex};

use gruve_converse::{Helpers, Players, TellSound};
use gruve_events::{Effect, Event};

#[derive(Default)]
struct State {
    tell: Option<TellSound>,
    is_playing: bool,
    /// What it was told to do.
    orders: Vec<Effect>,
}

/// It does what it is told, and says whether it can be heard.
#[derive(Clone, Default)]
pub struct Music(Arc<Mutex<State>>);

impl Players for Music {
    fn carry_out(&self, effect: &Effect) {
        self.0.lock().unwrap().orders.push(effect.clone());
        self.play(*effect == Effect::ResumeMedia);
    }
}

impl Music {
    /// Music that already plays, or that is there and silent.
    pub fn new(is_playing: bool) -> Music {
        let music = Music::default();
        music.0.lock().unwrap().is_playing = is_playing;
        music
    }

    pub fn helpers(&self) -> Helpers {
        let music = self.clone();
        Helpers {
            players: Some(Box::new(move |tell| {
                let playing = music.0.lock().unwrap().is_playing;
                tell(Event::PcAudio { playing });
                music.0.lock().unwrap().tell = Some(tell);
                Ok(Box::new(music))
            })),
            ..Helpers::default()
        }
    }

    pub fn play(&self, playing: bool) {
        let mut state = self.0.lock().unwrap();
        state.is_playing = playing;
        if let Some(tell) = &state.tell {
            tell(Event::PcAudio { playing });
        }
    }

    pub fn list_orders(&self) -> Vec<Effect> {
        self.0.lock().unwrap().orders.clone()
    }
}
