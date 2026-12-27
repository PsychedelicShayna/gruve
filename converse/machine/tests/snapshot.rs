//! A new subscriber gets one picture of everything that is open.

use gruve_events::{Envelope, Event, VERSION};
use gruve_machine::{Limits, Machine};
use serde_json::{Value, json};

fn feed(machine: &mut Machine, events: &[Value]) {
    for event in events {
        let seq = machine.snapshot().seq + 1;
        let event: Event = serde_json::from_value(event.clone()).unwrap();
        machine.step(&Envelope {
            v: VERSION,
            seq,
            mono_ms: seq * 100,
            audio: 0,
            cause: None,
            event,
        });
    }
}

#[test]
fn a_snapshot_shows_everything_that_is_open() {
    let mut machine = Machine::new(Limits::default());
    feed(
        &mut machine,
        &[
            json!({"type": "typed", "text": "Order one."}),
            json!({"type": "judge.failed", "ask": 1, "problem": "timeout"}),
            json!({"type": "agent.down", "problem": "usage"}),
            json!({"type": "typed", "text": "Order two."}),
            json!({"type": "judge.failed", "ask": 2, "problem": "timeout"}),
            json!({"type": "agent.up"}),
            json!({"type": "prompt.accepted", "prompt": 1}),
            json!({"type": "turn.started"}),
            json!({"type": "tool.call", "call": "a",
                "tool": {"report": {"state": "holding", "note": "A result."}}}),
        ],
    );

    assert_eq!(
        serde_json::to_value(machine.snapshot()).unwrap(),
        json!({
            "seq": 9,
            "ear": "off",
            "window_until_ms": null,
            "utterances": [{"utt": 2, "began": "typed", "stage": "sent", "segments": []}],
            "parked": [],
            "kept": [{"utt": 1, "why": {"not_sent": "usage"}, "text": "Order one."}],
            "held": {"state": "holding", "note": "A result."},
            "asks": [],
            "workers": [],
            "run_open": true,
            "speaking": null,
            "last_bad": null
        })
    );
}

#[test]
fn the_wake_name_still_counts_when_retry_might_be_an_answer() {
    use gruve_events::{Began, Command, Effect, Ending, Phrase, Window};
    for (began, named) in [
        (Began::Wake(Phrase::NumberOne), true),
        (Began::Wake(Phrase::Computer), true),
        (Began::Window(Window::Long), false),
    ] {
        let mut machine = Machine::new(Limits::default());
        feed(
            &mut machine,
            &[
                json!({"type": "typed", "text": "Order one."}),
                json!({"type": "judge.failed", "ask": 1, "problem": "timeout"}),
                json!({"type": "agent.down", "problem": "usage"}),
                json!({"type": "typed", "text": "Order two."}),
                json!({"type": "judge.failed", "ask": 2, "problem": "timeout"}),
                json!({"type": "agent.up"}),
                json!({"type": "prompt.accepted", "prompt": 1}),
                json!({"type": "turn.started"}),
                json!({"type": "tool.call", "call": "a",
                "tool": {"report": {"state": "holding", "note": "A result."}}}),
            ],
        );
        let effects = machine.step(&Envelope {
            v: VERSION,
            seq: 10,
            mono_ms: 1_000,
            audio: 0,
            cause: None,
            event: Event::Addressed {
                began,
                from: 0,
                text: "Try again.".into(),
            },
        });
        assert_eq!(
            effects.iter().any(|effect| matches!(
                effect,
                Effect::Emit(Event::UttEnded {
                    ending: Ending::Command(Command::TryAgain),
                    ..
                })
            )),
            named
        );
    }
}

#[test]
fn a_snapshot_shows_who_is_working_and_what_is_asked() {
    let mut machine = Machine::new(Limits::default());
    feed(
        &mut machine,
        &[
            json!({"type": "typed", "text": "Fill in the form."}),
            json!({"type": "judge.failed", "ask": 1, "problem": "timeout"}),
            json!({"type": "agent.up"}),
            json!({"type": "prompt.accepted", "prompt": 1}),
            json!({"type": "turn.started"}),
            json!({"type": "tool.call", "call": "a",
                "tool": {"report": {"state": "received", "note": "On it."}}}),
            json!({"type": "tool.call", "call": "b",
                "tool": {"delegate": {"task": "Fill it in.", "kind": "hands", "steps": [],
                    "worker": null, "folder": null, "stop": false}}}),
            json!({"type": "worker.progress", "worker": 1, "line": "page 2"}),
            json!({"type": "desk.ask", "ask": 1, "worker": 1, "what": "click \"Send\"",
                "serious": true}),
        ],
    );

    let snapshot = serde_json::to_value(machine.snapshot()).unwrap();
    assert_eq!(
        snapshot["workers"],
        json!([{"worker": 1, "kind": "hands", "line": "page 2"}])
    );
    assert_eq!(
        snapshot["asks"],
        json!([{"ask": 1, "what": "click \"Send\"", "serious": true}])
    );
    assert_eq!(snapshot["run_open"], true);
}

#[test]
fn a_snapshot_shows_the_words_of_an_order_that_is_being_spoken() {
    let mut machine = Machine::new(Limits::default());
    feed(
        &mut machine,
        &[
            json!({"type": "mic.up", "source": "desk"}),
            json!({"type": "key.talk", "down": true}),
            json!({"type": "speech.start", "seg": 1, "sample": 1600}),
            json!({"type": "speech.end", "seg": 1, "from": 1600, "to": 3200}),
            json!({"type": "speech.start", "seg": 2, "sample": 4800}),
            json!({"type": "text.segment", "seg": 1, "rev": 2, "text": "Turn the page",
                "last": true, "witness": "clear"}),
            json!({"type": "speech.end", "seg": 2, "from": 4800, "to": 6400}),
            json!({"type": "text.segment", "seg": 2, "rev": 1, "text": "Said by the film.",
                "last": true, "witness": "echo"}),
        ],
    );

    // What the PC said itself is not among the words.
    let snapshot = serde_json::to_value(machine.snapshot()).unwrap();
    assert_eq!(snapshot["ear"], "capturing");
    assert_eq!(
        snapshot["utterances"],
        json!([{"utt": 1, "began": "key", "stage": "collecting",
            "segments": [{"seg": 1, "rev": 2, "text": "Turn the page"}]}])
    );
}
