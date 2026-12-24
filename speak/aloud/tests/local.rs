//! The local voice, with a script in the place of `gruve-phonon`. The shell is the program, and the
//! script is its model.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gruve_aloud::{LocalVoice, Voice};
use gruve_events::Problem;
use tempfile::TempDir;

/// Answers each line with one part of two samples, 1.0 and -2.0, and notes the line.
const ANSWER: &str = r#"
printf 'READY\n'
while IFS= read -r line; do
    printf '%s\n' "$line" >> "$0.lines"
    printf '\010\000\000\000\000\000\200\077\000\000\000\300\000\000\000\000'
done
"#;
const WARM_UP: &str = "Yes.";

struct Script {
    folder: TempDir,
}

impl Script {
    fn new(text: &str) -> Script {
        let folder = TempDir::new().unwrap();
        let script = Script { folder };
        fs::write(script.path("voice"), text).unwrap();
        script
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    fn open(&self, longest_wait: Duration) -> LocalVoice {
        LocalVoice::with_longest_wait("/bin/sh".into(), self.path("voice"), longest_wait)
    }

    fn list_lines(&self) -> Vec<String> {
        let lines = fs::read_to_string(self.path("voice.lines")).unwrap_or_default();
        lines.lines().map(str::to_owned).collect()
    }
}

const PATIENT: Duration = Duration::from_secs(10);
const IMPATIENT: Duration = Duration::from_millis(300);

fn say(voice: &mut LocalVoice, sentence: &str) -> (Result<(), Problem>, Vec<f32>) {
    let mut samples = Vec::new();
    let said = voice.say(sentence, &mut |part| {
        samples.extend_from_slice(part);
        true
    });
    (said, samples)
}

#[test]
fn it_gives_the_sound_of_each_sentence_alone() {
    let script = Script::new(ANSWER);
    let mut voice = script.open(PATIENT);
    for _ in 0..2 {
        assert_eq!(say(&mut voice, "One\ntwo."), (Ok(()), vec![1.0, -2.0]));
    }
    // The program would never answer to this.
    assert_eq!(say(&mut voice, " \n"), (Ok(()), vec![]));
    assert_eq!(script.list_lines(), [WARM_UP, "One two.", "One two."]);
}

#[test]
fn an_interrupted_program_starts_again() {
    let script = Script::new(ANSWER);
    let mut voice = script.open(PATIENT);
    assert_eq!(voice.say("One.", &mut |_| false), Ok(()));
    assert_eq!(say(&mut voice, "Two."), (Ok(()), vec![1.0, -2.0]));
    let lines = script.list_lines();
    assert_eq!(lines[lines.len() - 2..], [WARM_UP, "Two."]);
}

#[test]
fn a_program_that_ends_is_started_again() {
    // It answers to the warm-up and one line.
    let once = ANSWER.replace("done", "    [ \"$line\" = Yes. ] || exit 0\ndone");
    let script = Script::new(&once);
    let mut voice = script.open(PATIENT);
    for _ in 0..3 {
        assert_eq!(say(&mut voice, "One."), (Ok(()), vec![1.0, -2.0]));
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn a_program_that_breaks_off_is_a_failure() {
    for text in [
        "exit 1",
        "printf 'HELLO\n'; sleep 5",
        "printf 'READY\n'; read -r line; printf '\\000\\000\\000\\001'; sleep 5",
        "printf 'READY\n'; read -r line; printf '\\010\\000\\000\\000\\000'",
    ] {
        let script = Script::new(text);
        let mut voice = script.open(PATIENT);
        let begun = Instant::now();
        assert_eq!(say(&mut voice, "One.").0, Err(Problem::Voice), "{text}");
        assert!(begun.elapsed() < Duration::from_secs(3), "{text}");
    }
    let nowhere = PathBuf::from("/nowhere/voice");
    let mut voice = LocalVoice::new(nowhere.clone(), nowhere);
    assert_eq!(say(&mut voice, "One.").0, Err(Problem::Voice));
}

#[test]
fn a_stuck_program_does_not_hold_anybody_up() {
    let script = Script::new("printf 'READY\n'; exec sleep 30");
    let mut voice = script.open(IMPATIENT);
    assert_eq!(say(&mut voice, "One.").0, Err(Problem::Timeout));

    // Nobody has to wait for that either.
    let mut voice = script.open(PATIENT);
    let begun = Instant::now();
    assert_eq!(voice.say("One.", &mut |_| false), Ok(()));
    assert!(begun.elapsed() < Duration::from_secs(1));
}
