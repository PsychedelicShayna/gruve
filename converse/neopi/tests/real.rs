//! Checks the assumptions about NeoPi against the program itself. No model is called and
//! nothing is spent.
//!
//! ```sh
//! NEOPI=npi-nightly cargo test --test real -- --ignored
//! ```

use std::path::PathBuf;
use std::time::Duration;

use gruve_events::Event;
use gruve_neopi::{Assistant, Conversation, Launch, NeoPi};
use serde_json::{Value, json};
use tempfile::TempDir;

fn launch(folder: &TempDir) -> Launch {
    let working_folder = folder.path().join("empty");
    std::fs::create_dir_all(&working_folder).unwrap();
    Launch {
        program: PathBuf::from(std::env::var_os("NEOPI").expect("NEOPI names the program")),
        model: None,
        thinking: "low".to_owned(),
        instructions: gruve_orders::INSTRUCTIONS.to_owned(),
        working_folder,
        conversation: Some(Conversation::in_folder(folder.path().join("session")).unwrap()),
    }
}

async fn start(launch: &Launch) -> anyhow::Result<Assistant> {
    Assistant::start(NeoPi::launch(launch)?, launch.conversation.clone(), 1).await
}

async fn wait_for(assistant: &mut Assistant, wanted: Event) {
    let search = async { while assistant.next().await.expect("it ended").event != wanted {} };
    tokio::time::timeout(Duration::from_secs(20), search)
        .await
        .unwrap();
}

fn current(launch: &Launch) -> PathBuf {
    launch
        .conversation
        .as_ref()
        .unwrap()
        .find_current()
        .unwrap()
        .expect("the session file is noted")
}

#[tokio::test]
#[ignore = "starts the real NeoPi"]
async fn a_fresh_conversation_survives_a_restart() {
    let folder = tempfile::tempdir().unwrap();
    let launch = launch(&folder);

    let mut assistant = start(&launch).await.unwrap();
    let first = current(&launch);
    assistant.new_session(2).await.unwrap();
    wait_for(&mut assistant, Event::NewSessionDone { ok: true }).await;
    let second = current(&launch);
    assert_ne!(first, second);

    let why = format!("{:#}", start(&launch).await.err().expect("it is in use"));
    assert!(why.starts_with("another NeoPi, process "), "{why}");

    drop(assistant);
    let mut assistant = start(&launch).await.unwrap();
    assert_eq!(current(&launch), second);
    wait_for(&mut assistant, Event::AgentUp).await;
    assistant.stop().await.unwrap();
    assistant.abort_retry().await.unwrap();
    assistant.probe(3).await.unwrap();
    // The answers to the commands before it are signs of life too, but nobody asked for those.
    let probe = async { while assistant.next().await.expect("it ended").cause != Some(3) {} };
    tokio::time::timeout(Duration::from_secs(20), probe)
        .await
        .unwrap();
}

fn tool_names(state: &Value) -> Vec<&str> {
    state["dumpTools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect()
}

#[tokio::test]
#[ignore = "starts the real NeoPi"]
async fn only_our_tools_exist_and_they_outlive_a_session() {
    let folder = tempfile::tempdir().unwrap();
    let mut neopi = NeoPi::launch(&launch(&folder)).unwrap();
    neopi
        .greet(gruve_orders::tools(), &["agent_start"])
        .await
        .unwrap();

    let state = json!({"type": "get_state", "includeDump": true});
    let before = neopi.request(state.clone()).await.unwrap();
    assert_eq!(tool_names(&before), ["report", "speak", "delegate"]);
    assert_eq!(before["approvalMode"], "yolo");

    neopi.request(json!({"type": "new_session"})).await.unwrap();
    let after = neopi.request(state).await.unwrap();
    assert_eq!(tool_names(&after), ["report", "speak", "delegate"]);
}
