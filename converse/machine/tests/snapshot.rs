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
            json!({"type": "tool.call", "call": "b", "tool": {"delegate": {"task": "More.",
                "kind": "scout", "steps": [], "worker": null, "folder": null, "stop": false}}}),
            json!({"type": "tool.call", "call": "c",
                "tool": {"speak": {"text": "Listen.", "worker": null, "purpose": "answer"}}}),
            json!({"type": "worker.progress", "worker": 1, "line": "page 3"}),
            json!({"type": "voice.sentence", "speech": 1, "index": 1, "of": 2}),
            json!({"type": "desk.ask", "ask": 7, "worker": 1, "what": "click", "serious": true}),
        ],
    );

    assert_eq!(
        serde_json::to_value(machine.snapshot()).unwrap(),
        json!({
            "seq": 14,
            "ear": "off",
            "window_until_ms": null,
            "utterances": [{"utt": 2, "began": "typed", "stage": "sent", "segments": []}],
            "parked": [],
            "kept": [{"utt": 1, "why": {"not_sent": "usage"}, "text": "Order one."}],
            "held": {"state": "holding", "note": "A result."},
            "asks": [{"ask": 7, "what": "click", "serious": true}],
            "workers": [{"worker": 1, "kind": "scout", "line": "page 3"}],
            "run_open": true,
            "speaking": {"speech": 1, "sentence": 1, "of": 2},
            "last_bad": null
        })
    );
}
