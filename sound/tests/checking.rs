//! The check of a sound pack finds what is wrong with it.

use std::path::Path;
use std::process::{Command, Output};

use tempfile::TempDir;

fn check(folder: Option<&Path>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_gruve-sound"));
    if let Some(folder) = folder {
        command.arg("--pack").arg(folder);
    }
    command.arg("check").output().unwrap()
}

/// Whether the pack passes, the table, and the complaints.
fn check_text(text: &str) -> (bool, String, String) {
    let folder = TempDir::new().unwrap();
    let start = "format = 1\nname = \"Mine\"\nextends = \"default\"\n";
    std::fs::write(folder.path().join("pack.toml"), format!("{start}{text}")).unwrap();
    let output = check(Some(folder.path()));
    let [table, complaints] =
        [output.stdout, output.stderr].map(|text| String::from_utf8(text).unwrap());
    (output.status.success(), table, complaints)
}

#[test]
fn the_built_in_pack_has_no_problems() {
    let output = check(None);
    let printed = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{printed}");
    // One line for each of the 24 sounds.
    assert_eq!(printed.matches(" dBTP").count(), 24);
}

#[test]
fn two_sounds_that_are_alike_are_found_at_any_level() {
    let text = "[cue.\"engine.kept\"]\nvoice = \"glass\"\nnotes = \"A5:90 D6:60\"\npeak_dbtp = -35.0\n\
                [cue.\"engine.sent\"]\nvoice = \"glass\"\nnotes = \"A5:90 D6:60\"\npeak_dbtp = -20.0";
    let (is_fine, table, _) = check_text(text);
    assert!(!is_fine);
    assert_eq!(table.matches("TOO SIMILAR").count(), 2, "{table}");
    assert!(table.contains("engine.sent (100.0 %)"), "{table}");
}

#[test]
fn silence_at_the_end_does_not_hide_a_twin() {
    let text = "[cue.\"engine.kept\"]\nvoice = \"glass\"\nnotes = \"A4:10\"\npeak_dbtp = -25.0\n\
                [cue.\"engine.sent\"]\nvoice = \"glass\"\nnotes = \"A4:10 .1\"\npeak_dbtp = -25.0";
    let (is_fine, table, _) = check_text(text);
    assert!(!is_fine);
    assert_eq!(table.matches("TOO SIMILAR").count(), 2, "{table}");
}

#[test]
fn a_broken_sound_is_a_problem_and_a_silent_one_is_not() {
    let (is_fine, _, complaints) = check_text("[cue.\"engine.kept\"]\nfile = \"missing.wav\"");
    assert!(!is_fine);
    assert!(
        complaints.contains("engine.kept: missing.wav"),
        "{complaints}"
    );

    let (is_fine, table, _) = check_text("[cue.\"engine.working\"]\nsilent = true");
    assert!(is_fine && !table.contains("engine.working"), "{table}");
}

#[test]
fn short_high_notes_are_told_apart_wherever_they_begin() {
    // An octave apart. The pauses move them to different places within a hundredth of a second.
    for pause in [".3", ".8"] {
        let text = format!(
            "[cue.\"engine.kept\"]\nvoice = \"glass\"\nnotes = \"{pause} A6:4\"\npeak_dbtp = -25.0\n\
             [cue.\"engine.sent\"]\nvoice = \"glass\"\nnotes = \"{pause} A7:4\"\npeak_dbtp = -25.0"
        );
        let (is_fine, table, complaints) = check_text(&text);
        assert!(is_fine, "{table}{complaints}");
    }
}
