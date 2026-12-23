//! What happens with packs that are incomplete, broken or silent.

use std::fs;
use std::path::Path;

use gruve_sound::{Cue, Pack, SAMPLE_RATE, State};
use tempfile::TempDir;

const HEADER: &str = "format = 1\nname = \"Mine\"\n";

fn write_pack(folder: &Path, text: &str) {
    fs::create_dir_all(folder).unwrap();
    fs::write(folder.join("pack.toml"), text).unwrap();
}

fn load_pack(text: &str) -> Pack {
    let folder = TempDir::new().unwrap();
    write_pack(folder.path(), text);
    Pack::load(folder.path()).unwrap()
}

/// A pack that extends the built-in one and has these cues.
fn load_cues(cues: &str) -> Pack {
    load_pack(&format!("{HEADER}extends = \"default\"\n{cues}"))
}

fn write_wav(path: &Path, rate: u32, channels: u16, seconds: f32, level: f32) {
    let format = hound::WavSpec {
        channels,
        sample_rate: rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, format).unwrap();
    for index in 0..(rate as f32 * seconds) as u32 {
        let wave = (index as f32 * 500.0 * std::f32::consts::TAU / rate as f32).sin();
        for _ in 0..channels {
            writer
                .write_sample((wave * level * 32767.0) as i16)
                .unwrap();
        }
    }
    writer.finalize().unwrap();
}

fn highest(samples: &[f32]) -> f32 {
    samples
        .iter()
        .fold(0.0, |highest, sample| highest.max(sample.abs()))
}

#[test]
fn a_cue_of_its_own_replaces_only_that_cue() {
    let pack =
        load_cues("[cue.\"engine.sent\"]\nvoice = \"bell\"\nnotes = \"C4:100\"\npeak_dbtp = -20");
    let built_in = Pack::built_in();

    assert_eq!(pack.complaints(), [] as [&str; 0]);
    assert_eq!(pack.sound(Cue::Sent).len(), SAMPLE_RATE as usize / 10);
    assert_eq!(pack.sound(Cue::Listening), built_in.sound(Cue::Listening));
}

#[test]
fn a_broken_cue_keeps_its_old_sound_and_is_mentioned_once() {
    let broken = [
        "voice = \"glass\"\nnotes = \"H6:70\"\npeak_dbtp = -25",
        "voice = \"glass\"\nnotes = \"D6:2001\"\npeak_dbtp = -25",
        "voice = \"glass\"\nnotes = \"D6:4294967295 D6:70\"\npeak_dbtp = -25",
        "voice = \"glass\"\nnotes = \"D6:70\"\npeak_dbtp = 3",
        "voice = \"glass\"\nnotes = \"D6:70\"\npeak_dbtp = nan",
        "voice = \"glass\"\nnotes = \"D6:70\"\npeak_dbtp = -1000",
        "voice = \"glass\"\nnotes = \"D6:70\"",
        "voice = \"trombone\"\nnotes = \"D6:70\"\npeak_dbtp = -25",
        "voice = \"glass\"\nnotes = \"D6:70\"\npeak_dbtp = -25\nvolume = 11",
        "file = \"missing.wav\"",
        "file = \"missing.wav\"\nsilent = true",
        "",
    ];
    for entry in broken {
        let pack = load_cues(&format!("[cue.\"engine.sent\"]\n{entry}"));
        assert_eq!(
            pack.sound(Cue::Sent),
            Pack::built_in().sound(Cue::Sent),
            "{entry}"
        );
        assert_eq!(
            pack.complaints().len(),
            1,
            "{entry}: {:?}",
            pack.complaints()
        );
        assert_eq!(pack.complaints()[0].lines().count(), 1, "{entry}");
        assert!(
            pack.complaints()[0].contains("engine.sent"),
            "{:?}",
            pack.complaints()
        );
    }
}

#[test]
fn an_assistant_cue_may_last_longer_than_an_engine_cue() {
    let entry = "voice = \"bell\"\nnotes = \"D4:2500\"\npeak_dbtp = -25";
    let pack = load_cues(&format!("[cue.\"say.yes\"]\n{entry}"));
    assert_eq!(pack.complaints(), [] as [&str; 0]);
    assert_eq!(pack.sound(Cue::Say(State::Yes)).len(), 120_000);
}

#[test]
fn an_unknown_cue_is_mentioned() {
    let pack = load_cues("[cue.\"engine.sneeze\"]\nsilent = true");
    assert_eq!(pack.complaints().len(), 1);
    assert!(pack.complaints()[0].contains("engine.sneeze"));
}

#[test]
fn missing_cues_are_mentioned_unless_the_pack_extends_another() {
    let pack = load_pack(HEADER);
    assert_eq!(pack.sound(Cue::Sent), Pack::built_in().sound(Cue::Sent));
    assert_eq!(pack.complaints().len(), 1);
    assert!(pack.complaints()[0].contains("engine.sent"));

    assert_eq!(load_cues("").complaints(), [] as [&str; 0]);
}

#[test]
fn a_cue_can_be_silent_but_an_error_cannot() {
    let pack = load_cues("[cue.\"say.yes\"]\nsilent = true\n[cue.\"error.send\"]\nsilent = true");

    assert!(pack.sound(Cue::Say(State::Yes)).is_empty());
    assert_eq!(
        pack.sound(Cue::ErrorSend),
        Pack::built_in().sound(Cue::ErrorSend)
    );
    assert_eq!(pack.complaints().len(), 1);
    assert!(pack.complaints()[0].contains("error.send"));
}

#[test]
fn a_pack_can_extend_another_folder() {
    let packs = TempDir::new().unwrap();
    let cue = |name, ms| {
        format!("[cue.\"{name}\"]\nvoice = \"glass\"\nnotes = \"D6:{ms}\"\npeak_dbtp = -25\n")
    };
    let below = format!(
        "{HEADER}extends = \"default\"\n{}{}",
        cue("engine.sent", 100),
        cue("engine.kept", 100)
    );
    write_pack(&packs.path().join("below"), &below);
    let above = format!(
        "{HEADER}extends = \"../below\"\n{}{}",
        cue("engine.sent", 200),
        cue("engine.kept", 0)
    );
    write_pack(&packs.path().join("above"), &above);

    let pack = Pack::load(&packs.path().join("above")).unwrap();
    assert_eq!(pack.complaints().len(), 1);
    assert!(pack.complaints()[0].contains("engine.kept"));
    assert_eq!(pack.sound(Cue::Sent).len(), 9600);
    assert_eq!(pack.sound(Cue::Kept).len(), 4800);
    assert_eq!(pack.sound(Cue::Closed), Pack::built_in().sound(Cue::Closed));
}

#[test]
fn a_pack_that_extends_itself_or_nothing_still_has_every_sound() {
    for extends in [".", "nowhere"] {
        let pack = load_pack(&format!("{HEADER}extends = \"{extends}\""));
        assert_eq!(pack.sound(Cue::Sent), Pack::built_in().sound(Cue::Sent));
        assert_eq!(pack.complaints().len(), 1, "{:?}", pack.complaints());
    }
}

#[test]
fn a_file_is_converted_and_trimmed() {
    let folder = TempDir::new().unwrap();
    let sounds = folder.path().join("sounds");
    fs::create_dir(&sounds).unwrap();
    write_wav(&sounds.join("chirp.wav"), 44_100, 2, 0.5, 0.5);
    write_pack(
        &folder.path().join("pack"),
        &format!(
            "{HEADER}extends = \"default\"\nroot = \"{}\"\n\
             [cue.\"engine.sent\"]\nfile = \"chirp.wav\"\ntrim_db = -6.0",
            sounds.display()
        ),
    );

    let pack = Pack::load(&folder.path().join("pack")).unwrap();
    assert_eq!(pack.complaints(), [] as [&str; 0]);
    assert_eq!(pack.sound(Cue::Sent).len(), 24_000);
    let level = highest(pack.sound(Cue::Sent));
    assert!((level - 0.25).abs() < 0.01, "{level}");
}

#[test]
fn a_file_that_is_outside_too_long_too_loud_or_silent_is_refused() {
    let folder = TempDir::new().unwrap();
    let pack_folder = folder.path().join("pack");
    fs::create_dir(&pack_folder).unwrap();
    write_wav(&folder.path().join("outside.wav"), 48_000, 1, 0.2, 0.1);
    std::os::unix::fs::symlink("../outside.wav", pack_folder.join("link.wav")).unwrap();
    write_wav(&pack_folder.join("long.wav"), 48_000, 1, 2.1, 0.1);
    write_wav(&pack_folder.join("loud.wav"), 48_000, 1, 0.2, 1.0);
    write_wav(&pack_folder.join("nothing.wav"), 48_000, 1, 0.2, 0.0);
    fs::write(pack_folder.join("text.wav"), "not a sound").unwrap();

    for file in [
        "../outside.wav",
        "link.wav",
        "long.wav",
        "loud.wav",
        "nothing.wav",
        "text.wav",
    ] {
        write_pack(
            &pack_folder,
            &format!("{HEADER}extends = \"default\"\n[cue.\"engine.sent\"]\nfile = \"{file}\""),
        );
        let pack = Pack::load(&pack_folder).unwrap();
        assert_eq!(
            pack.sound(Cue::Sent),
            Pack::built_in().sound(Cue::Sent),
            "{file}"
        );
        assert_eq!(
            pack.complaints().len(),
            1,
            "{file}: {:?}",
            pack.complaints()
        );
    }
}

#[test]
fn a_folder_without_a_usable_pack_is_an_error() {
    let folder = TempDir::new().unwrap();
    assert!(Pack::load(folder.path()).is_err());

    for text in ["", "format = 2\nname = \"Mine\"", "format = 1", "not toml"] {
        write_pack(folder.path(), text);
        assert!(Pack::load(folder.path()).is_err(), "{text}");
    }
}
