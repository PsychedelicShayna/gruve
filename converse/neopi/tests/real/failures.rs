//! How NeoPi reports a failed request.

use std::time::Duration;

use gruve_events::{Event, Problem, PromptId};
use gruve_neopi::{Assistant, Delivery};
use tokio::net::TcpListener;
use tokio::task::JoinSet;
use tokio::time::timeout;

use crate::provider::{launch, provide};

/// A gateway of NeoPi's own kind. NeoPi judges its failures later than those of a provider.
const NO_GATEWAY: &str = "no connection to a gateway";

/// What the turn and the prompt say about the same failure.
async fn fail(port: u16, transport: &str) -> (Option<Problem>, Option<Problem>) {
    let folder = tempfile::tempdir().unwrap();
    let mut assistant = Assistant::launch(&launch(folder.path(), port, transport, false), 1)
        .await
        .unwrap();
    assistant
        .prompt(PromptId(1), "Hello.", Delivery::Interrupt, 2)
        .await
        .unwrap();

    let mut turn = None;
    loop {
        match assistant.next().await.expect("it ended").event {
            Event::TurnEnded { error, .. } => turn = error,
            Event::PromptDone { error, .. } => return (turn, error),
            _ => {}
        }
    }
}

#[tokio::test]
#[ignore = "starts the real NeoPi"]
async fn a_turn_and_its_prompt_name_the_same_problem() {
    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let nobody = closed.local_addr().unwrap().port();

    let quota = r#"{"error": {"code": "insufficient_quota", "message": "You exceeded your current quota"}}"#;
    let limit = r#"{"error": {"message": "Your monthly spend limit has been reached"}}"#;
    let key = r#"{"error": {"message": "Invalid API key"}}"#;
    let request = r#"{"error": {"message": "Unknown parameter"}}"#;
    let cases = [
        ("no connection", nobody, Problem::Network),
        (NO_GATEWAY, nobody, Problem::Network),
        (
            "quota",
            provide("429 Too Many Requests", quota).await.0,
            Problem::Usage,
        ),
        (
            "spending limit",
            provide("403 Forbidden", limit).await.0,
            Problem::Usage,
        ),
        (
            "key",
            provide("401 Unauthorized", key).await.0,
            Problem::SignIn,
        ),
        (
            "request",
            provide("400 Bad Request", request).await.0,
            Problem::Agent,
        ),
        (
            "nonsense",
            provide("200 OK", "data: {\"nonsense\": tru\n\n").await.0,
            Problem::Agent,
        ),
    ];

    // Only now, or one of the others could have been given this port.
    drop(closed);

    let mut runs = JoinSet::new();
    for (name, port, problem) in cases {
        runs.spawn(async move {
            let transport = match name {
                NO_GATEWAY => r#""transport": "pi-native","#,
                _ => "",
            };
            let said = timeout(Duration::from_secs(90), fail(port, transport)).await;
            (name, said.expect(name), (Some(problem), Some(problem)))
        });
    }
    let mut wrong = vec![];
    while let Some(run) = runs.join_next().await {
        let (name, said, expected) = run.unwrap();
        if said != expected {
            wrong.push(format!("{name}: {said:?} instead of {expected:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
