//! Tool calls as a model writes them, good and bad.

use gruve_events::{Kind, Outcome, Purpose, Report, Step, Tool, WorkerId};
use gruve_orders::{
    INSTRUCTIONS, WorkerResult, nothing_to_read, read_call, read_result, speaking, tools,
    unknown_worker, worker_started,
};
use serde_json::{Value, json};

fn choices(tool: &str, field: &str) -> Vec<Value> {
    let definitions = tools();
    let definition = definitions
        .iter()
        .find(|definition| definition["name"] == tool);
    definition.unwrap()["parameters"]["properties"][field]["enum"]
        .as_array()
        .unwrap()
        .clone()
}

/// The sentence the model reads about a bad call.
fn complaint(name: &str, arguments: Value) -> String {
    match read_call(name, &arguments) {
        Tool::Invalid { name: called, why } => {
            assert_eq!(called, name);
            why.strip_suffix(" Nothing was done. Correct the call and repeat it.")
                .unwrap_or_else(|| panic!("{why}"))
                .to_owned()
        }
        tool => panic!("{arguments} was read as {tool:?}"),
    }
}

#[test]
fn every_choice_the_model_is_offered_can_be_read() {
    let states = choices("report", "state");
    assert_eq!(states.len(), 11);
    for state in states {
        let tool = read_call("report", &json!({"state": state, "note": "Here it is."}));
        let expected = serde_json::from_value(state).unwrap();
        assert_eq!(
            tool,
            Tool::Report(Report {
                state: expected,
                note: "Here it is.".to_owned()
            })
        );
    }

    for purpose in choices("speak", "purpose") {
        let tool = read_call("speak", &json!({"text": "Hello.", "purpose": purpose}));
        assert!(matches!(tool, Tool::Speak { .. }), "{tool:?}");
    }

    for kind in choices("delegate", "kind") {
        let arguments = json!({"task": "Look.", "kind": kind, "steps": [{"do": "picture"}]});
        let tool = read_call("delegate", &arguments);
        assert!(matches!(tool, Tool::Delegate { .. }), "{tool:?}");
    }
}

#[test]
fn null_counts_as_missing_everywhere() {
    let arguments = json!({
        "task": "Find the article in the picture.", "kind": "scout",
        "worker": null, "folder": null, "stop": null,
        "steps": [
            {"do": "key", "key": "Left", "times": 2, "gap_ms": 100, "ms": null, "x": null},
            {"do": "key", "key": "space", "times": null, "gap_ms": null},
            {"do": "wait", "ms": 500, "key": null},
            {"do": "picture", "text": null},
        ],
    });
    let Tool::Delegate {
        kind,
        steps,
        worker,
        folder,
        stop,
        ..
    } = read_call("delegate", &arguments)
    else {
        panic!("not read");
    };
    assert_eq!(
        (kind, worker, folder, stop),
        (Some(Kind::Scout), None, None, false)
    );
    assert_eq!(
        steps[0],
        Step::Key {
            key: "Left".to_owned(),
            times: 2,
            gap_ms: 100
        }
    );
    assert_eq!(
        steps[1],
        Step::Key {
            key: "space".to_owned(),
            times: 1,
            gap_ms: 50
        }
    );
    assert_eq!(steps[2..], [Step::Wait { ms: 500 }, Step::Picture]);

    assert_eq!(
        complaint("report", json!({"state": "yes", "note": null})),
        "`note` is missing."
    );
}

#[test]
fn received_needs_no_words() {
    let tool = read_call("report", &json!({"state": "received", "note": ""}));
    assert!(matches!(tool, Tool::Report(_)), "{tool:?}");
}

#[test]
fn speak_takes_text_or_a_worker() {
    let own = read_call(
        "speak",
        &json!({"text": "It has two.", "purpose": "answer", "worker": ""}),
    );
    let expected = Tool::Speak {
        text: "It has two.".to_owned(),
        worker: None,
        purpose: Purpose::Answer,
    };
    assert_eq!(own, expected);

    let left = read_call(
        "speak",
        &json!({"worker": "w3", "purpose": "reading", "text": null}),
    );
    let expected = Tool::Speak {
        text: String::new(),
        worker: Some(WorkerId(3)),
        purpose: Purpose::Reading,
    };
    assert_eq!(left, expected);
}

#[test]
fn steps_alone_need_no_kind_and_a_worker_can_be_stopped_without_words() {
    let steps = read_call(
        "delegate",
        &json!({"task": "", "steps": [{"do": "picture"}]}),
    );
    assert!(
        matches!(
            steps,
            Tool::Delegate {
                kind: Some(Kind::Hands),
                ..
            }
        ),
        "{steps:?}"
    );

    let blank = json!({"task": " \n", "steps": [{"do": "picture"}]});
    assert_eq!(read_call("delegate", &blank), steps);

    let stop = read_call(
        "delegate",
        &json!({"task": "", "worker": "w1", "stop": true}),
    );
    assert!(matches!(
        stop,
        Tool::Delegate {
            worker: Some(WorkerId(1)),
            stop: true,
            ..
        }
    ));
}

#[test]
fn a_bad_call_is_explained() {
    let step = |step: Value| json!({"task": "", "steps": [{"do": "picture"}, step]});
    let cases = [
        ("report", json!({"note": "Done."}), "`state` is missing."),
        (
            "report",
            json!({"state": "done", "note": "Done."}),
            "`state` must be one of received, progress, yes, no, holding, needs_input, unclear, \
             declined, failed, cancelled, complete.",
        ),
        (
            "report",
            json!({"state": "yes", "note": 5}),
            "`note` must be text.",
        ),
        (
            "report",
            json!({"state": "yes", "note": "é".repeat(301)}),
            "`note` may have at most 300 characters.",
        ),
        (
            "report",
            json!({"state": "yes", "note": "Yes.", "sound": "bell"}),
            "There is no `sound`.",
        ),
        ("report", json!("yes"), "The arguments must be an object."),
        (
            "report",
            json!({"state": "failed", "note": " "}),
            "`note` is empty. Say in one sentence what happened or what you need.",
        ),
        (
            "speak",
            json!({"purpose": "answer", "text": " "}),
            "Give `text`, or the `worker` whose text is to be read.",
        ),
        (
            "speak",
            json!({"purpose": "answer", "text": "Hello.", "worker": "w1"}),
            "Give either `text` or `worker`, not both.",
        ),
        (
            "speak",
            json!({"purpose": "reading", "worker": "the scout"}),
            "`worker` must be the name of a worker, for example w1.",
        ),
        (
            "speak",
            json!({"purpose": "reading", "worker": "w01"}),
            "`worker` must be the name of a worker, for example w1.",
        ),
        (
            "delegate",
            json!({"task": " "}),
            "Write down the `task`, or give `steps`.",
        ),
        (
            "delegate",
            json!({"task": "Look."}),
            "A new worker needs a `kind`: scout or hands.",
        ),
        (
            "delegate",
            json!({"task": "Choose a key.", "kind": "hands"}),
            "Use bash for computer work. Hands needs exact steps.",
        ),
        (
            "delegate",
            json!({"task": "Tidy up.", "kind": "builder"}),
            "`kind` must be one of scout, hands.",
        ),
        (
            "delegate",
            json!({"task": "", "stop": true}),
            "Name the `worker` to stop.",
        ),
        (
            "delegate",
            json!({"task": "", "steps": "Left"}),
            "`steps` must be a list.",
        ),
        (
            "delegate",
            json!({"task": "", "steps": vec![json!({"do": "picture"}); 21]}),
            "`steps` may have at most 20 entries.",
        ),
        (
            "delegate",
            step(json!({"do": "key"})),
            "`steps[1]`: missing field `key`.",
        ),
        (
            "delegate",
            step(json!({"do": "key", "key": "Left", "times": 21})),
            "`steps[1].times` must be from 1 to 20.",
        ),
        (
            "delegate",
            step(json!({"do": "wait", "ms": 0.5})),
            "`steps[1].ms` must be a whole number.",
        ),
        (
            "delegate",
            step(json!({"do": "click", "x": 3_000_000_000_u32, "y": 1})),
            "`steps[1].x` must be from -2147483648 to 2147483647.",
        ),
        (
            "delegate",
            json!({"task": "", "worker": "w1", "stop": "yes"}),
            "`stop` must be true or false.",
        ),
        (
            "delegate",
            step(json!({"do": "click", "x": 1, "y": 1, "times": 2})),
            "`steps[1]`: \"click\" has no `times`.",
        ),
        (
            "delegate",
            json!({"task": "", "worker": "w1", "stop": true, "steps": [{"do": "picture"}]}),
            "A call can stop a worker or give `steps`, not both.",
        ),
        ("shell", json!({}), "There is no tool called `shell`."),
    ];
    for (name, arguments, why) in cases {
        assert_eq!(complaint(name, arguments), why);
    }
}

#[test]
fn a_worker_hands_in_its_result() {
    let outcomes = [
        ("done", Outcome::Finished),
        ("partly", Outcome::Partly),
        ("failed", Outcome::Failed),
    ];
    for (name, outcome) in outcomes {
        let result = json!({"outcome": name, "report": "Six of nine.", "aloud": null});
        let expected = WorkerResult {
            outcome,
            report: "Six of nine.".to_owned(),
            aloud: None,
        };
        assert_eq!(read_result(&result), Ok(expected));
    }

    let aloud = json!({"outcome": "done", "report": "Ready.", "aloud": "Water it weekly."});
    assert_eq!(
        read_result(&aloud).unwrap().aloud.unwrap(),
        "Water it weekly."
    );

    let too_long = json!({"outcome": "done", "report": "Ready.", "aloud": "a".repeat(60_001)});
    assert_eq!(
        read_result(&too_long).unwrap_err(),
        "`aloud` may have at most 60000 characters. Correct the call and repeat it."
    );

    let silent = json!({"outcome": "failed", "report": " "});
    assert_eq!(
        read_result(&silent).unwrap_err(),
        "`report` is empty. Say what you found, or why it failed. \
         Correct the call and repeat it."
    );
}

#[test]
fn calls_are_answered_in_words() {
    assert_eq!(
        speaking(600, Purpose::Reading),
        "Speaking, about 40 seconds. End your turn. You will be told when it has ended."
    );
    assert_eq!(
        speaking(1, Purpose::Answer),
        "Speaking, about 1 second. End your turn. \
         Their reply, if any, arrives as your next message."
    );
    assert_eq!(
        worker_started(WorkerId(1)),
        "Worker w1 started. Its result arrives as a message. \
         End your turn unless you have more to start."
    );
    assert!(unknown_worker(WorkerId(9)).starts_with("There is no worker w9."));
    assert!(nothing_to_read(WorkerId(2)).starts_with("Worker w2 left no text"));
}

#[test]
fn the_instructions_name_every_tool_and_never_mention_sound() {
    for tool in tools() {
        let name = format!("`{}`", tool["name"].as_str().unwrap());
        assert!(INSTRUCTIONS.contains(&name), "{name}");
    }
    for native in ["bash", "read"] {
        assert!(INSTRUCTIONS.contains(&format!("`{native}`")));
    }
    let instructions = INSTRUCTIONS.to_lowercase();
    for word in ["sound", "beep", "bell"] {
        assert!(!instructions.contains(word), "{word}");
    }
}
