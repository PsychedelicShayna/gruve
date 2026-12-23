//! The `gruve-sound` program: hear the cues and learn them.

mod learn;
mod player;

use std::path::PathBuf;

use anyhow::Result;
use clap::builder::{PossibleValuesParser, TypedValueParser};
use clap::{Parser, Subcommand};
use gruve_sound::{Cue, Pack};

use crate::player::Player;

#[derive(Parser)]
#[command(about = "Short sounds that tell where a dictation or conversation stands")]
struct Arguments {
    /// Folder of a sound pack to use instead of the built-in one
    #[arg(long, global = true, value_name = "FOLDER")]
    pack: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Play cues by name
    Play {
        #[arg(required = true, value_parser = cue_parser())]
        cues: Vec<Cue>,
    },
    /// Hear every cue with its meaning, then guess them in a short quiz
    Learn,
}

fn cue_parser() -> impl TypedValueParser<Value = Cue> {
    PossibleValuesParser::new(Cue::ALL.map(Cue::name)).try_map(Cue::try_from)
}

fn load_pack(folder: Option<PathBuf>) -> Result<Pack> {
    let pack = match folder {
        Some(folder) => Pack::load(&folder)?,
        None => Pack::built_in(),
    };
    for complaint in pack.complaints() {
        eprintln!("gruve-sound: {complaint}");
    }
    Ok(pack)
}

fn main() -> Result<()> {
    let arguments = Arguments::parse();
    let pack = load_pack(arguments.pack)?;

    match arguments.command {
        Command::Play { cues } => {
            let player = Player::open(&pack)?;
            cues.into_iter().try_for_each(|cue| player.play(cue))
        }
        Command::Learn => learn::learn(&pack),
    }
}
