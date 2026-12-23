//! Plays one cue and waits until it has been heard.

use std::sync::mpsc::Receiver;
use std::time::Duration;

use anyhow::{Context, Result};
use gruve_sound::{Cue, Output, Pack, Played, Sound};

/// Longer than any cue takes on a working speaker.
const PATIENCE: Duration = Duration::from_secs(6);

pub struct Player {
    sound: Sound,
    played: Receiver<Played>,
}

impl Player {
    pub fn open(pack: &Pack) -> Result<Player> {
        let sound = Sound::open(pack, Output::Speaker)?;
        let played = sound.events();
        Ok(Player { sound, played })
    }

    pub fn play(&self, cue: Cue) -> Result<()> {
        self.sound.cue(cue, 0, 0);
        self.played
            .recv_timeout(PATIENCE)
            .context("nothing was played; is there an audio output?")?;
        Ok(())
    }
}
