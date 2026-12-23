//! Which cues a dictation gives. The streams have the form of the real service with invented text.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::thread;

use gruve_sound::Cue;
use gruve_sound::dictation::{Signal, follow_service};
use serde_json::json;
use tempfile::TempDir;

type Step<'a> = (&'a str, &'a str, Option<&'a str>);

const IDLE: Step = ("idle", "idle", None);

/// Serves these states to one subscriber, then hangs up. Returns the cues that followed.
fn cues_for(steps: &[Step]) -> Vec<Cue> {
    let folder = TempDir::new().unwrap();
    let socket = folder.path().join("control.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let lines: Vec<String> = steps
        .iter()
        .map(|(state, pipeline, error)| {
            json!({
                "state": state, "pipeline": pipeline, "error": error,
                "engine": "example", "connected": true, "usage": null,
            })
            .to_string()
        })
        .collect();

    let service = thread::spawn(move || {
        let (mut connection, _) = listener.accept().unwrap();
        let mut request = String::new();
        BufReader::new(&connection).read_line(&mut request).unwrap();
        assert_eq!(request, "{\"command\":\"subscribe\"}\n");
        for line in lines {
            writeln!(connection, "{line}").unwrap();
        }
    });

    let mut cues = Vec::new();
    follow_service(&socket, |signal| {
        if let Signal::Play(cue) = signal {
            cues.push(cue);
        }
    })
    .unwrap();
    service.join().unwrap();
    cues
}

#[test]
fn every_stage_of_a_dictation_is_heard() {
    let cues = cues_for(&[
        IDLE,
        ("starting", "idle", None),
        ("recording", "idle", None),
        ("transcribing", "idle", None),
        ("delivering", "idle", None),
        ("delivering", "processing tidy", None),
        ("delivering", "processing polish", None),
        ("delivering", "delivering", None),
        ("delivering", "idle", None),
        IDLE,
    ]);
    assert_eq!(
        cues,
        [
            Cue::Listening,
            Cue::Transcribing,
            Cue::Transcribed,
            Cue::Sent
        ]
    );
}

#[test]
fn an_engine_that_listens_in_phrases_is_heard_for_each_phrase() {
    let cues = cues_for(&[
        IDLE,
        ("starting", "idle", None),
        ("connected", "idle", None),
        ("connected", "processing tidy", None),
        ("connected", "delivering", None),
        ("connected", "idle", None),
        ("connected", "processing tidy", None),
        ("connected", "delivering", None),
        ("connected", "idle", None),
        ("delivering", "idle", None),
        IDLE,
    ]);
    assert_eq!(
        cues,
        [
            Cue::Listening,
            Cue::Transcribed,
            Cue::Sent,
            Cue::Transcribed,
            Cue::Sent
        ]
    );
}

#[test]
fn raw_text_after_a_failed_clean_up_is_heard_as_such() {
    let warning = Some("tidy failed (timeout); delivered raw transcript");
    let cues = cues_for(&[
        ("delivering", "processing tidy", None),
        ("delivering", "delivering", None),
        ("delivering", "idle", warning),
        ("idle", "idle", warning),
        ("starting", "idle", None),
        ("recording", "idle", None),
        IDLE,
    ]);
    assert_eq!(cues, [Cue::Raw, Cue::Sent, Cue::Listening]);
}

#[test]
fn each_failure_is_heard_once_and_says_where_it_happened() {
    let failed = Some("example failure");
    let cases: [(&str, &[Step], &[Cue]); 5] = [
        (
            "the engine does not start",
            &[IDLE, ("starting", "idle", None), ("error", "idle", failed)],
            &[Cue::ErrorEngine],
        ),
        (
            "the microphone is lost, but the rest is still delivered",
            &[
                ("recording", "idle", None),
                ("error", "idle", failed),
                ("delivering", "idle", failed),
                ("delivering", "delivering", failed),
                ("delivering", "idle", None),
                ("error", "idle", failed),
            ],
            &[Cue::ErrorEngine, Cue::Sent],
        ),
        (
            "recognition fails",
            &[
                ("recording", "idle", None),
                ("transcribing", "idle", None),
                ("error", "idle", failed),
            ],
            &[Cue::Transcribing, Cue::ErrorTranscribe],
        ),
        (
            "the engine sends broken text",
            &[
                ("transcribing", "idle", None),
                ("transcribing", "error", Some("speech: example")),
                ("error", "error", Some("speech: example")),
            ],
            &[Cue::ErrorTranscribe],
        ),
        (
            "delivery fails",
            &[
                ("delivering", "delivering", None),
                ("delivering", "error", failed),
                ("error", "error", failed),
            ],
            &[Cue::ErrorSend],
        ),
    ];
    for (name, steps, expected) in cases {
        assert_eq!(cues_for(steps), expected, "{name}");
    }
}

#[test]
fn a_failure_is_heard_again_in_the_next_dictation() {
    let cues = cues_for(&[
        ("error", "error", Some("example failure")),
        ("starting", "error", None),
        ("error", "error", Some("example failure")),
    ]);
    assert_eq!(cues, [Cue::ErrorEngine]);
}

#[test]
fn what_is_already_going_on_stays_silent() {
    for state in ["recording", "transcribing", "delivering"] {
        // Still silent when only the number of connected engines or the usage changes.
        let steps = [(state, "idle", None), (state, "idle", None), IDLE];
        assert_eq!(cues_for(&steps), [], "{state}");
    }
    assert_eq!(cues_for(&[("error", "error", Some("example failure"))]), []);
}

#[test]
fn a_service_that_vanishes_is_an_error_only_during_a_dictation() {
    assert_eq!(cues_for(&[IDLE]), []);
    assert_eq!(
        cues_for(&[IDLE, ("recording", "idle", None)]),
        [Cue::Listening, Cue::ErrorEngine]
    );
    assert_eq!(
        cues_for(&[("idle", "delivering", None)]),
        [Cue::ErrorEngine]
    );
}

#[test]
fn an_unexpected_line_is_reported_without_its_content() {
    let folder = TempDir::new().unwrap();
    let socket = folder.path().join("control.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    thread::spawn(move || {
        let (mut connection, _) = listener.accept().unwrap();
        writeln!(connection, "{{\"text\": \"an invented secret\"}}").unwrap();
    });

    let why = format!("{:#}", follow_service(&socket, |_| ()).unwrap_err());
    assert!(
        why.contains("unexpected") && !why.contains("secret"),
        "{why}"
    );
}
