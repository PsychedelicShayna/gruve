//! Every trace must go exactly as it is written down, and every row of the tables must have one.

mod player;

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use player::Player;

const TRACES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../bench/converse/traces");

/// Rows without a number: what each report does, how a run closes, and what becomes of a question.
const NAMED_ROWS: &[&str] = &[
    "report.received",
    "report.progress",
    "report.yes",
    "report.no",
    "report.holding",
    "report.needs_input",
    "report.unclear",
    "report.declined",
    "report.failed",
    "report.cancelled",
    "report.complete",
    "close.reported",
    "close.silent",
    "ask.open",
    "ask.answered",
    "ask.gone",
    "ask.failed",
];

/// What the machine cannot do yet: listen, speak, and ask about a step on the desktop.
fn list_rows_to_come() -> BTreeSet<String> {
    let ear = (1..=27).map(|number| format!("E{number}"));
    let spoken = (1..=19).chain([29]).map(|number| format!("U{number}"));
    let speech = (1..=9).map(|number| format!("M{number}"));
    // A sound is no answer to a question for words.
    let other_tools = [12, 19].map(|number| format!("T{number}"));
    let questions = ["ask.open", "ask.answered", "ask.gone", "ask.failed"].map(str::to_owned);
    let to_come = ear.chain(spoken).chain(speech).chain(other_tools);
    to_come.chain(questions).collect()
}

fn list_all_rows() -> BTreeSet<String> {
    let numbered = [("E", 27), ("U", 31), ("T", 26), ("M", 9)]
        .into_iter()
        .flat_map(|(table, last)| (1..=last).map(move |number| format!("{table}{number}")));
    let named = ["U24a", "U24b"].iter().chain(NAMED_ROWS);
    numbered.chain(named.map(|name| name.to_string())).collect()
}

fn find_traces() -> Vec<PathBuf> {
    let mut traces: Vec<_> = fs::read_dir(TRACES)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|kind| kind == "jsonl"))
        .collect();
    traces.sort();
    traces
}

fn is_recording() -> bool {
    std::env::var_os("RECORD_TRACES").is_some()
}

#[test]
fn every_trace_goes_as_written() {
    for path in find_traces() {
        let written = fs::read_to_string(&path).unwrap();
        let played = Player::play(&written).lines;
        if is_recording() {
            fs::write(&path, played.join("\n") + "\n").unwrap();
            continue;
        }

        let written: Vec<_> = written.lines().collect();
        for (number, line) in played.iter().enumerate() {
            let expected = written.get(number).copied().unwrap_or("nothing more");
            assert_eq!(line, expected, "{}:{}", path.display(), number + 1);
        }
        assert_eq!(played.len(), written.len(), "{}", path.display());
    }
}

#[test]
fn every_row_has_a_trace() {
    // The files are being written at this very moment.
    if is_recording() {
        return;
    }

    let covered: BTreeSet<_> = find_traces()
        .iter()
        .flat_map(|path| Player::play(&fs::read_to_string(path).unwrap()).rows)
        .map(str::to_owned)
        .collect();
    let to_come = list_rows_to_come();
    let all = list_all_rows();

    let unknown: Vec<_> = covered.difference(&all).collect();
    assert!(unknown.is_empty(), "rows that no table has: {unknown:?}");
    let forgotten: Vec<_> = to_come.intersection(&covered).collect();
    assert!(forgotten.is_empty(), "no longer to come: {forgotten:?}");
    let missing: Vec<_> = all
        .iter()
        .filter(|row| !covered.contains(*row) && !to_come.contains(*row))
        .collect();
    assert!(missing.is_empty(), "rows without a trace: {missing:?}");
}
