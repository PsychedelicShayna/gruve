//! The machine stays pure: it may use the shared types and nothing else.

use std::process::Command;

use serde_json::Value;

const ALLOWED: &[&str] = &["gruve-events", "serde"];

#[test]
fn it_depends_on_the_shared_types_alone() {
    let output = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--no-deps",
            "--offline",
            "--format-version",
            "1",
        ])
        .args([
            "--manifest-path",
            concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"),
        ])
        .output()
        .unwrap();
    let metadata: Value = serde_json::from_slice(&output.stdout).unwrap();
    let dependencies = metadata["packages"][0]["dependencies"].as_array().unwrap();

    let forbidden: Vec<_> = dependencies
        .iter()
        .filter(|dependency| dependency["kind"] != "dev")
        .map(|dependency| dependency["name"].as_str().unwrap())
        .filter(|name| !ALLOWED.contains(name))
        .collect();
    assert!(forbidden.is_empty(), "{forbidden:?}");
}
