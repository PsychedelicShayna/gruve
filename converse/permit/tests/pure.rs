//! The rules must not be able to look anything up or act. Another dependency could change that.

use std::process::Command;

use serde_json::Value;

#[test]
fn it_depends_on_the_shared_types_only() {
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
    let dependencies: Vec<_> = metadata["packages"][0]["dependencies"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|dependency| dependency["kind"] != "dev")
        .map(|dependency| dependency["name"].as_str().unwrap())
        .collect();

    assert_eq!(dependencies, ["gruve-events"]);
}
