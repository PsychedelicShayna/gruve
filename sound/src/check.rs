//! Looks over a sound pack: what is broken, how long and loud each sound is, and which ones could
//! be taken for each other.

use anyhow::{Result, bail};
use gruve_sound::{Cue, Pack, Picture, SAMPLE_RATE, true_peak};

/// Above this, two sounds count as too much alike. A guess that was never tested on people; in the
/// built-in pack, no two reach it.
const TOO_SIMILAR: f32 = 0.9;

struct Measured {
    cue: Cue,
    length_ms: usize,
    peak_dbtp: f64,
    picture: Picture,
}

/// Cues that are silent on purpose are left out.
fn measure_sounds(pack: &Pack) -> Vec<Measured> {
    Cue::ALL
        .into_iter()
        .filter(|&cue| !pack.sound(cue).is_empty())
        .map(|cue| {
            let samples = pack.sound(cue);
            Measured {
                cue,
                length_ms: samples.len() * 1000 / SAMPLE_RATE as usize,
                peak_dbtp: true_peak(samples),
                picture: Picture::of(samples),
            }
        })
        .collect()
}

fn find_closest<'a>(sound: &Measured, sounds: &'a [Measured]) -> Option<(&'a Measured, f32)> {
    sounds
        .iter()
        .filter(|other| other.cue != sound.cue)
        .map(|other| (other, sound.picture.similarity(&other.picture)))
        .max_by(|(_, one), (_, another)| one.total_cmp(another))
}

/// Prints a table. Fails if something is wrong with the pack.
pub fn check(pack: &Pack) -> Result<()> {
    let sounds = measure_sounds(pack);
    let mut is_fine = pack.complaints().is_empty();

    println!("{}\n", pack.name());
    println!("{:19} {:>7} {:>11}   most like", "sound", "length", "peak");
    for sound in &sounds {
        print!(
            "{:19} {:4} ms {:6.1} dBTP",
            sound.cue.name(),
            sound.length_ms,
            sound.peak_dbtp
        );
        let Some((closest, similarity)) = find_closest(sound, &sounds) else {
            println!();
            continue;
        };
        let is_too_similar = similarity > TOO_SIMILAR;
        let warning = if is_too_similar { "  TOO SIMILAR" } else { "" };
        println!(
            "   {} ({:.1} %){warning}",
            closest.cue.name(),
            100.0 * similarity
        );
        is_fine &= !is_too_similar;
    }

    let limit = 100.0 * TOO_SIMILAR;
    if !is_fine {
        bail!("a sound is broken, or two are more than {limit:.0} % alike; see above");
    }
    println!("\nNo sound is broken, and no two are more than {limit:.0} % alike.");
    Ok(())
}
