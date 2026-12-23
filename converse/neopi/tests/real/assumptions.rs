//! What the client takes for granted about NeoPi.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;

use gruve_events::{Event, PromptId};
use gruve_neopi::{Assistant, Conversation, Delivery, Launch, NeoPi};
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::{sleep, timeout};

use crate::provider::{ANSWER, launch, provide};

async fn wait_for(assistant: &mut Assistant, wanted: Event) {
    let search = async { while assistant.next().await.expect("it ended").event != wanted {} };
    timeout(Duration::from_secs(20), search).await.unwrap();
}

/// NeoPi writes a session file only when there is something to keep.
async fn talk(assistant: &mut Assistant, prompt: PromptId) {
    assistant
        .prompt(prompt, "Hello.", Delivery::Interrupt, 2)
        .await
        .unwrap();
    let done = Event::PromptDone {
        prompt,
        error: None,
        aborted: false,
    };
    wait_for(assistant, done).await;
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
    let (port, _requests) = provide("200 OK", ANSWER).await;
    let mut launch = launch(folder.path(), port, "", false);
    launch.conversation = Some(Conversation::in_folder(folder.path().join("session")).unwrap());

    let mut assistant = Assistant::launch(&launch, 1).await.unwrap();
    talk(&mut assistant, PromptId(1)).await;
    let first = current(&launch);
    assistant.new_session(2).await.unwrap();
    wait_for(&mut assistant, Event::NewSessionDone { ok: true }).await;
    talk(&mut assistant, PromptId(2)).await;
    let second = current(&launch);
    assert_ne!(first, second);

    let refused = Assistant::launch(&launch, 1).await.err();
    let why = format!("{:#}", refused.expect("it is in use"));
    assert!(why.starts_with("another NeoPi, process "), "{why}");

    assistant.end().await.unwrap();
    let mut assistant = Assistant::launch(&launch, 1).await.unwrap();
    assert_eq!(current(&launch), second);
    wait_for(&mut assistant, Event::AgentUp).await;
    assistant.stop().await.unwrap();
    assistant.abort_retry().await.unwrap();
    assistant.probe(3).await.unwrap();
    // The answers to the commands before it are signs of life too, but nobody asked for those.
    let probe = async { while assistant.next().await.expect("it ended").cause != Some(3) {} };
    timeout(Duration::from_secs(20), probe).await.unwrap();
}

/// Sends a prompt and returns the names of all tools that the model is offered.
async fn offer_tools(
    neopi: &mut NeoPi,
    requests: &mut UnboundedReceiver<Value>,
) -> BTreeSet<String> {
    neopi
        .send(&json!({"id": "hello", "type": "prompt", "message": "Hello."}))
        .await
        .unwrap();
    let turn = async { while neopi.next_frame().await.unwrap()["type"] != "prompt_result" {} };
    timeout(Duration::from_secs(20), turn).await.unwrap();

    // Before its first prompt to a model that it doesn't know, NeoPi tries out how it thinks.
    let mut names = BTreeSet::new();
    while let Ok(request) = requests.try_recv() {
        let tools = request["tools"].as_array().into_iter().flatten();
        names.extend(tools.map(|tool| tool["function"]["name"].as_str().unwrap().to_owned()));
    }
    names
}

#[tokio::test]
#[ignore = "starts the real NeoPi"]
async fn only_our_tools_exist_and_they_outlive_a_session() {
    let folder = tempfile::tempdir().unwrap();
    let (port, mut requests) = provide("200 OK", ANSWER).await;
    let mut neopi = NeoPi::launch(&launch(folder.path(), port, "", false)).unwrap();
    let state = neopi
        .greet(gruve_orders::tools(), &["agent_end"])
        .await
        .unwrap();
    assert_eq!(state["approvalMode"], "yolo");

    let ours = ["report", "speak", "delegate"].map(str::to_owned).into();
    assert_eq!(offer_tools(&mut neopi, &mut requests).await, ours);
    neopi.request(json!({"type": "new_session"})).await.unwrap();
    assert_eq!(offer_tools(&mut neopi, &mut requests).await, ours);
}

/// NeoPi can let further models follow a conversation: an advisor, and a chronicler that keeps a
/// record. Here the person has both.
#[tokio::test]
#[ignore = "starts the real NeoPi"]
async fn only_the_assistant_hears_the_conversation() {
    let folder = tempfile::tempdir().unwrap();
    let (port, mut requests) = provide("200 OK", ANSWER).await;
    let mut launch = launch(folder.path(), port, "", false);
    launch.conversation = Some(Conversation::in_folder(folder.path().join("session")).unwrap());

    let mut assistant = Assistant::launch(&launch, 1).await.unwrap();
    talk(&mut assistant, PromptId(1)).await;
    talk(&mut assistant, PromptId(2)).await;
    // The others would begin when a turn has ended.
    sleep(Duration::from_secs(5)).await;

    let beginning = gruve_orders::INSTRUCTIONS.lines().next().unwrap();
    let mut heard = 0;
    while let Ok(request) = requests.try_recv() {
        let messages = &request["messages"];
        if messages.to_string().contains("Hello.") {
            heard += 1;
            let instructions = messages[0]["content"].to_string();
            assert!(
                instructions.contains(beginning),
                "another model heard it: {messages}"
            );
        }
    }
    assert!(heard >= 2, "{heard}");
}
