//! Which cues a dictation gives. The streams have the form of the real service with invented text.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::thread;

use gruve_sound::Cue;
use gruve_sound::dictation::{Signal, follow_activity, follow_service};
use serde_json::json;
use tempfile::TempDir;

type Step<'a> = (&'a str, &'a str, Option<&'a str>);

const IDLE: Step = ("idle", "idle", None);

/// Serves these states to one subscriber, then hangs up. Returns the signals that followed.
fn signals_for(steps: &[Step]) -> Vec<Signal> {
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

    let mut signals = Vec::new();
    follow_service(&socket, |signal| signals.push(signal)).unwrap();
    service.join().unwrap();
    signals
}

fn cues_for(steps: &[Step]) -> Vec<Cue> {
    let cue_of = |signal| match signal {
        Signal::Play(cue) => Some(cue),
        Signal::GetReady | Signal::Rest => None,
    };
    signals_for(steps).into_iter().filter_map(cue_of).collect()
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
    let cases: [(&str, &[Step], &[Cue]); 10] = [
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
        (
            "a command in place of delivery fails",
            &[
                ("delivering", "processing tidy", None),
                ("delivering", "processing 90-vim.action", None),
                ("delivering", "error", failed),
                ("error", "error", failed),
            ],
            &[Cue::ErrorAction],
        ),
        (
            "a step before the command fails, so the command is given up",
            &[
                ("delivering", "processing 10-tidy", None),
                ("delivering", "error", failed),
                ("error", "error", failed),
            ],
            &[Cue::ErrorAction],
        ),
        (
            "one phrase does not arrive, the next does, then the engine fails",
            &[
                ("recording", "delivering", None),
                ("recording", "error", failed),
                ("recording", "delivering", failed),
                ("recording", "idle", None),
                ("error", "idle", Some("connection closed")),
            ],
            &[Cue::ErrorSend, Cue::Sent, Cue::ErrorEngine],
        ),
        (
            "two phrases do not arrive, for different reasons",
            &[
                ("connected", "delivering", None),
                ("connected", "error", failed),
                ("connected", "error", Some("no input method")),
                ("delivering", "error", Some("no input method")),
                ("error", "error", Some("no input method")),
            ],
            &[Cue::ErrorSend, Cue::ErrorSend],
        ),
        (
            "one phrase does not arrive, then the rest cannot be recognised",
            &[
                ("recording", "delivering", None),
                ("recording", "error", failed),
                ("transcribing", "error", failed),
                ("error", "error", Some("no answer")),
            ],
            &[Cue::ErrorSend, Cue::Transcribing, Cue::ErrorTranscribe],
        ),
    ];
    for (name, steps, expected) in cases {
        assert_eq!(cues_for(steps), expected, "{name}");
    }
}

#[test]
fn a_failure_is_heard_again_in_the_next_dictation() {
    let failed = Some("example failure");
    let broken_text = Some("speech: example");
    let cases: [(&str, &[Step], &[Cue]); 9] = [
        // The service clears the error for a new dictation, but not the pipeline.
        (
            "the engine, after a failed delivery",
            &[
                ("error", "error", failed),
                ("starting", "error", None),
                ("error", "error", failed),
            ],
            &[Cue::ErrorEngine],
        ),
        (
            "broken text, twice",
            &[
                ("connected", "idle", None),
                ("connected", "error", broken_text),
                ("error", "error", broken_text),
                ("starting", "error", None),
                ("connected", "error", None),
                ("connected", "error", broken_text),
                ("error", "error", broken_text),
            ],
            &[Cue::ErrorTranscribe, Cue::Listening, Cue::ErrorTranscribe],
        ),
        // A broken input method fails before the service says that it is starting.
        (
            "no start at all, after a good dictation",
            &[
                ("transcribing", "idle", None),
                ("delivering", "delivering", None),
                ("delivering", "idle", None),
                IDLE,
                ("error", "idle", failed),
            ],
            &[Cue::Sent, Cue::ErrorEngine],
        ),
        (
            "no start at all, after a failure and a change of engine",
            &[
                ("transcribing", "idle", None),
                ("error", "idle", failed),
                IDLE,
                ("error", "idle", failed),
            ],
            &[Cue::ErrorTranscribe, Cue::ErrorEngine],
        ),
        (
            "no start at all, for another reason than the failure still shown",
            &[
                ("error", "error", failed),
                ("error", "error", Some("no input method")),
                ("error", "error", Some("no input method")),
            ],
            &[Cue::ErrorEngine],
        ),
        (
            "an engine that fails and then exits",
            &[
                ("starting", "idle", None),
                ("error", "idle", failed),
                ("error", "idle", Some("engine exited 1")),
            ],
            &[Cue::ErrorEngine],
        ),
        (
            "an engine that exits before it connects",
            &[
                ("starting", "idle", None),
                ("error", "idle", Some("engine exited 1")),
                ("error", "idle", Some("")),
            ],
            &[Cue::ErrorEngine],
        ),
        (
            "an engine that exits while its last text fails to arrive",
            &[
                ("connected", "delivering", None),
                ("error", "delivering", Some("engine exited 1")),
                ("error", "error", failed),
            ],
            &[Cue::ErrorEngine, Cue::ErrorSend],
        ),
        // The service has a start sound of its own, and that fails.
        (
            "the recording, after a failed delivery",
            &[
                ("delivering", "delivering", None),
                ("delivering", "error", failed),
                ("error", "error", failed),
                ("starting", "error", None),
                ("recording", "error", None),
                ("recording", "error", Some("start sound failed: example")),
                ("error", "error", failed),
            ],
            &[Cue::ErrorSend, Cue::Listening, Cue::ErrorEngine],
        ),
    ];
    for (name, steps, expected) in cases {
        assert_eq!(cues_for(steps), expected, "{name}");
    }
}

#[test]
fn what_is_already_going_on_stays_silent() {
    for state in ["recording", "transcribing", "delivering"] {
        // Still silent when only the number of connected engines or the usage changes.
        let steps = [(state, "idle", None), (state, "idle", None), IDLE];
        assert_eq!(cues_for(&steps), [], "{state}");
    }
    assert_eq!(cues_for(&[("error", "error", Some("example failure"))]), []);

    // The service repeats the failure at the end of the recovery.
    let failed = Some("example failure");
    let recovery = [
        ("error", "idle", failed),
        ("delivering", "idle", failed),
        ("delivering", "delivering", failed),
        ("delivering", "idle", None),
        ("error", "idle", failed),
    ];
    for joined_at in 0..3 {
        assert_eq!(cues_for(&recovery[joined_at..]), [Cue::Sent], "{joined_at}");
    }
}

#[test]
fn a_service_that_vanishes_is_an_error_only_during_a_dictation() {
    assert_eq!(cues_for(&[IDLE]), []);
    assert_eq!(
        signals_for(&[IDLE, ("recording", "idle", None)]),
        [
            Signal::GetReady,
            Signal::Play(Cue::Listening),
            Signal::Play(Cue::ErrorEngine),
            Signal::Rest
        ]
    );
    assert_eq!(
        cues_for(&[("idle", "delivering", None)]),
        [Cue::ErrorEngine]
    );
}

/// Sends this state and then something unreadable. Returns the signals and the error.
fn follow_until_unreadable(state: &'static str) -> (Vec<Signal>, String) {
    let folder = TempDir::new().unwrap();
    let socket = folder.path().join("control.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    thread::spawn(move || {
        let (mut connection, _) = listener.accept().unwrap();
        let mut request = String::new();
        BufReader::new(&connection).read_line(&mut request).unwrap();
        let status = json!({"state": state, "pipeline": "idle", "error": null});
        writeln!(connection, "{status}").unwrap();
        writeln!(connection, "{{\"text\": \"an invented secret\"}}").unwrap();
    });

    let mut signals = Vec::new();
    let result = follow_service(&socket, |signal| signals.push(signal));
    (signals, format!("{:#}", result.unwrap_err()))
}

#[test]
fn losing_an_active_subscription_cannot_signal_idle_to_a_listener() {
    let folder = TempDir::new().unwrap();
    let socket = folder.path().join("control.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let service = thread::spawn(move || {
        for state in ["recording", "invalid", "idle"] {
            let (mut connection, _) = listener.accept().unwrap();
            let mut request = String::new();
            BufReader::new(&connection).read_line(&mut request).unwrap();
            if state == "invalid" {
                writeln!(connection, "malformed").unwrap();
            } else {
                writeln!(
                    connection,
                    "{}",
                    json!({"state": state, "pipeline": "idle"})
                )
                .unwrap();
            }
        }
    });
    let mut activity = Vec::new();
    follow_activity(&socket, |v| activity.push(v)).unwrap();
    assert_eq!(activity, [true]);
    assert!(follow_activity(&socket, |v| activity.push(v)).is_err());
    assert_eq!(activity, [true, true]);
    follow_activity(&socket, |v| activity.push(v)).unwrap();
    assert_eq!(activity, [true, true, false]);
    service.join().unwrap();
}

#[test]
fn an_unexpected_line_is_reported_without_its_content() {
    // Whatever was going on, nothing more follows from this connection.
    let (signals, why) = follow_until_unreadable("recording");
    assert_eq!(signals, [Signal::GetReady, Signal::Rest]);
    assert!(
        why.contains("unexpected") && !why.contains("secret"),
        "{why}"
    );

    // This repeats every second, and each `Rest` would keep the speaker open for longer.
    let (signals, _) = follow_until_unreadable("idle");
    assert_eq!(signals, []);
}

#[test]
fn a_dictation_has_a_beginning_and_an_end_even_without_words() {
    let start = [
        IDLE,
        ("starting", "idle", None),
        ("connected", "idle", None),
    ];
    let began = [Signal::GetReady, Signal::Play(Cue::Listening)];

    let without_words = [&start[..], &[("delivering", "idle", None), IDLE]].concat();
    assert_eq!(
        signals_for(&without_words),
        [&began[..], &[Signal::Rest]].concat()
    );

    // A phrase in between does not end it.
    let phrase = [
        ("connected", "delivering", None),
        ("connected", "idle", None),
    ];
    let with_phrase = [&start[..], &phrase, &[("delivering", "idle", None), IDLE]].concat();
    assert_eq!(
        signals_for(&with_phrase),
        [&began[..], &[Signal::Play(Cue::Sent), Signal::Rest]].concat()
    );
}

#[test]
fn a_dictation_that_is_already_going_on_has_an_end_too() {
    let steps = [
        ("connected", "idle", None),
        ("delivering", "idle", None),
        IDLE,
    ];
    assert_eq!(signals_for(&steps), [Signal::GetReady, Signal::Rest]);
}

#[test]
fn delivering_the_rest_of_a_broken_recording_counts_as_going_on() {
    let failed = Some("example failure");
    let signals = signals_for(&[
        ("recording", "idle", None),
        ("error", "idle", failed),
        ("delivering", "delivering", failed),
        ("delivering", "idle", None),
        ("error", "idle", failed),
    ]);
    let expected = [
        Signal::GetReady,
        Signal::Play(Cue::ErrorEngine),
        Signal::Rest,
        Signal::GetReady,
        Signal::Play(Cue::Sent),
        Signal::Rest,
    ];
    assert_eq!(signals, expected);
}

#[test]
fn text_that_is_delivered_after_the_engine_has_exited_has_an_end_too() {
    let failed = Some("engine exited 1");
    let signals = signals_for(&[
        ("recording", "idle", None),
        ("error", "idle", failed),
        // The service stays like this until the next dictation.
        ("delivering", "idle", failed),
        ("delivering", "delivering", failed),
        ("delivering", "idle", None),
    ]);
    let expected = [
        Signal::GetReady,
        Signal::Play(Cue::ErrorEngine),
        Signal::Rest,
        Signal::GetReady,
        Signal::Play(Cue::Sent),
        Signal::Rest,
    ];
    assert_eq!(signals, expected);
}

#[test]
fn a_cancel_is_confirmed_and_is_not_a_failure() {
    let cancelled = Some("cancelled");
    let failed = Some("example failure");
    let cases: [(&str, &[Step], &[Cue]); 6] = [
        (
            "while recording",
            &[
                ("connected", "idle", None),
                ("delivering", "idle", None),
                ("idle", "idle", cancelled),
            ],
            &[Cue::Closed],
        ),
        (
            "while starting",
            &[
                IDLE,
                ("starting", "idle", None),
                ("delivering", "idle", None),
                ("idle", "idle", cancelled),
            ],
            &[Cue::Closed],
        ),
        (
            "during delivery",
            &[
                ("transcribing", "idle", None),
                ("delivering", "delivering", None),
                ("delivering", "error", cancelled),
                ("idle", "idle", cancelled),
            ],
            &[Cue::Closed],
        ),
        (
            "during a command, while still recording",
            &[
                ("connected", "processing edit", None),
                ("connected", "error", cancelled),
                ("connected", "error", cancelled),
                ("delivering", "error", cancelled),
                ("idle", "idle", cancelled),
                ("idle", "idle", cancelled),
            ],
            &[Cue::Closed],
        ),
        (
            "and the next one fails",
            &[
                ("delivering", "delivering", None),
                ("delivering", "error", cancelled),
                ("idle", "idle", cancelled),
                ("starting", "idle", None),
                ("error", "idle", failed),
            ],
            &[Cue::Closed, Cue::ErrorEngine],
        ),
        (
            "before anyone followed",
            &[("idle", "idle", cancelled), ("idle", "idle", cancelled)],
            &[],
        ),
    ];
    for (name, steps, expected) in cases {
        assert_eq!(cues_for(steps), expected, "{name}");
    }
}

#[test]
fn a_cancel_is_confirmed_even_if_the_service_ends_before_it_is_done() {
    let cancelled = Some("cancelled");
    let closed = Signal::Play(Cue::Closed);
    let while_recording = [
        ("connected", "delivering", None),
        ("connected", "error", cancelled),
    ];
    assert_eq!(
        signals_for(&while_recording),
        [Signal::GetReady, closed, Signal::Rest]
    );
    let after_recording = [
        ("delivering", "delivering", None),
        ("delivering", "error", cancelled),
    ];
    assert_eq!(
        signals_for(&after_recording),
        [Signal::GetReady, Signal::Rest, closed]
    );
}

#[test]
fn a_text_without_a_backup_copy_is_not_raw() {
    let unsaved = Some("transcript backup failed: disk full");
    let cues = cues_for(&[
        ("delivering", "delivering", None),
        ("delivering", "idle", unsaved),
        ("idle", "idle", unsaved),
    ]);
    assert_eq!(cues, [Cue::Sent]);
}
