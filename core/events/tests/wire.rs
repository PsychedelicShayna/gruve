//! The stored examples are the wire format. Changing one changes every other part.

use std::collections::BTreeSet;
use std::fmt::Debug;

use gruve_events::{Cue, Effect, Envelope, Event, Line, Step, Subscribe, VERSION};
use serde::Serialize;
use serde::de::DeserializeOwned;

const EVENTS: &str = include_str!("examples/events.jsonl");
const EFFECTS_THAT_STAY: &str = include_str!("examples/effects-that-stay.jsonl");
const EFFECTS_THAT_LEAVE: &str = include_str!("examples/effects-that-leave.jsonl");
const SNAPSHOT: &str = include_str!("examples/snapshot.jsonl");

/// Reads each line and writes it again. Nothing may be lost or renamed on the way.
fn read_unchanged<T: Serialize + DeserializeOwned>(lines: &str) -> Vec<T> {
    lines
        .lines()
        .map(|line| {
            let value: T = serde_json::from_str(line).unwrap_or_else(|why| panic!("{why}: {line}"));
            assert_eq!(serde_json::to_string(&value).unwrap(), line);
            value
        })
        .collect()
}

/// The names serde knows, taken from its complaint about a name it does not know.
fn all_names<T: DeserializeOwned + Debug>(tag: &str) -> BTreeSet<String> {
    let complaint = serde_json::from_str::<T>(&format!(r#"{{"{tag}":"?"}}"#))
        .unwrap_err()
        .to_string();
    let (_, expected) = complaint.split_once("expected one of ").unwrap();
    expected
        .split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

fn names_in(values: &[impl Serialize], tag: &str) -> BTreeSet<String> {
    values
        .iter()
        .map(|value| {
            serde_json::to_value(value).unwrap()[tag]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect()
}

#[test]
fn every_event_has_an_example_that_survives_a_round_trip() {
    let envelopes: Vec<Envelope> = read_unchanged(EVENTS);
    assert!(envelopes.iter().all(|envelope| envelope.v == VERSION));

    let events: Vec<Event> = envelopes
        .into_iter()
        .map(|envelope| envelope.event)
        .collect();
    assert_eq!(names_in(&events, "type"), all_names::<Event>("type"));
    assert_eq!(events.len(), all_names::<Event>("type").len());
}

#[test]
fn every_effect_says_whether_it_leaves_the_machine() {
    let mut effects: Vec<Effect> = read_unchanged(EFFECTS_THAT_STAY);
    assert!(effects.iter().all(|effect| !effect.leaves_machine()));

    let leaving: Vec<Effect> = read_unchanged(EFFECTS_THAT_LEAVE);
    assert!(leaving.iter().all(Effect::leaves_machine));

    effects.extend(leaving);
    assert_eq!(names_in(&effects, "effect"), all_names::<Effect>("effect"));
}

#[test]
fn a_subscriber_can_tell_a_snapshot_from_an_event() {
    let snapshots: Vec<Line> = read_unchanged(SNAPSHOT);
    assert!(matches!(snapshots[..], [Line::Snapshot { .. }]));

    let events: Vec<Line> = read_unchanged(EVENTS);
    assert!(events.iter().all(|line| matches!(line, Line::Event(_))));

    let subscribe: Vec<Subscribe> = read_unchanged(r#"{"subscribe":true,"after":null}"#);
    assert_eq!(subscribe[0].after, None);
}

#[test]
fn every_cue_has_its_own_name() {
    let names: BTreeSet<&str> = Cue::ALL.into_iter().map(Cue::name).collect();
    assert_eq!(names.len(), Cue::ALL.len());

    for cue in Cue::ALL {
        let wire = serde_json::to_string(&cue).unwrap();
        assert_eq!(serde_json::from_str::<Cue>(&wire).unwrap(), cue);
    }
    assert!(serde_json::from_str::<Cue>(r#""engine.unheard_of""#).is_err());
}

#[test]
fn a_step_may_leave_out_the_obvious() {
    let press: Step = serde_json::from_str(r#"{"do":"key","key":"Left"}"#).unwrap();
    assert_eq!(
        press,
        Step::Key {
            key: "Left".into(),
            times: 1,
            gap_ms: 50
        }
    );

    let click: Step = serde_json::from_str(r#"{"do":"click","x":4,"y":6}"#).unwrap();
    assert_eq!(
        click,
        Step::Click {
            x: 4,
            y: 6,
            button: 1
        }
    );
}
