//! This crate only transforms text. Another dependency could give it a clock or a network.

use std::collections::BTreeSet;
use std::process::Command;

use serde_json::Value;

#[test]
fn it_depends_on_nothing_that_can_act() {
    let output = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--no-deps",
            "--offline",
            "--format-version",
            "1",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    let metadata: Value = serde_json::from_slice(&output.stdout).unwrap();
    let dependencies: BTreeSet<_> = metadata["packages"][0]["dependencies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|dependency| dependency["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        dependencies,
        BTreeSet::from(["gruve-events", "serde", "serde_json"])
    );
}
