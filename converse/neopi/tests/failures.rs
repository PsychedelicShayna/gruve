//! Checks how the real NeoPi reports a failed request, with a stand-in for the provider. No model
//! is called and nothing is spent. It takes most of a minute, because NeoPi tries hard to
//! reach a provider that does not answer.
//!
//! ```sh
//! NEOPI=npi-nightly cargo test --test failures -- --ignored
//! ```
//!
//! NeoPi gets a home folder of its own, because it keeps a log of refused requests there. `NEOPI`
//! must therefore not name a script that looks for the program in the home folder.

use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

use gruve_events::{Event, Problem, PromptId};
use gruve_neopi::{Assistant, Delivery, Launch};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;
use tokio::time::timeout;

/// A gateway of NeoPi's own kind. NeoPi judges its failures later than those of a provider.
const NO_GATEWAY: &str = "no connection to a gateway";

/// A provider that gives every request the same answer. Returns its port.
async fn provide(status: &'static str, body: &'static str) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                // Hanging up before the request has arrived would look like a lost connection.
                if read_request(&mut stream).await.is_none() {
                    return;
                }

                let kind = match status {
                    "200 OK" => "text/event-stream",
                    _ => "application/json",
                };
                let answer = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
                     Connection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(answer.as_bytes()).await.unwrap();
            });
        }
    });
    port
}

/// Reads one request to its end. Returns nothing if the connection ends before that.
async fn read_request(stream: &mut TcpStream) -> Option<()> {
    let mut stream = BufReader::new(stream);
    let mut length = 0;
    loop {
        let mut line = String::new();
        if stream.read_line(&mut line).await.ok()? == 0 {
            return None;
        }
        match line.trim_end().split_once(": ") {
            Some((name, value)) if name.eq_ignore_ascii_case("content-length") => {
                length = value.parse().ok()?;
            }
            Some(_) => {}
            // The first line has no colon, and an empty one ends the headers.
            None if line.trim_end().is_empty() => break,
            None => {}
        }
    }

    stream.read_exact(&mut vec![0; length]).await.ok()?;
    Some(())
}

/// NeoPi with settings of its own, in which the provider at `port` is the only one. `transport`
/// is empty, or chooses another way to reach it.
fn launch(folder: &Path, port: u16, transport: &str) -> Launch {
    let settings = folder.join("agent");
    let working_folder = folder.join("empty");
    fs::create_dir_all(&settings).unwrap();
    fs::create_dir_all(&working_folder).unwrap();

    let provider = format!(
        "{{\"providers\": {{\"stand-in\": {{\"baseUrl\": \"http://127.0.0.1:{port}/v1\", \
         \"api\": \"openai-completions\", {transport} \"auth\": \"none\", \
         \"models\": [{{\"id\": \"mute\", \
         \"name\": \"Mute\", \"input\": [\"text\"], \"contextWindow\": 100000, \
         \"maxTokens\": 1000}}]}}}}}}"
    );
    fs::write(settings.join("models.yml"), provider).unwrap();
    fs::write(settings.join("config.yml"), "retry:\n  enabled: false\n").unwrap();

    let neopi = std::env::var("NEOPI").expect("NEOPI names the program");
    let program = folder.join("neopi.sh");
    let script = format!(
        "#!/bin/sh\nexport HOME='{}' PI_CODING_AGENT_DIR='{}'\nexec {neopi} \"$@\"\n",
        folder.display(),
        settings.display()
    );
    fs::write(&program, script).unwrap();
    fs::set_permissions(&program, Permissions::from_mode(0o700)).unwrap();

    Launch {
        program,
        model: Some("stand-in/mute".to_owned()),
        thinking: "low".to_owned(),
        instructions: gruve_orders::INSTRUCTIONS.to_owned(),
        working_folder,
        conversation: None,
    }
}

/// What the turn and the prompt say about the same failure.
async fn fail(port: u16, transport: &str) -> (Option<Problem>, Option<Problem>) {
    let folder = tempfile::tempdir().unwrap();
    let mut assistant = Assistant::launch(&launch(folder.path(), port, transport), 1)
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
            provide("429 Too Many Requests", quota).await,
            Problem::Usage,
        ),
        (
            "spending limit",
            provide("403 Forbidden", limit).await,
            Problem::Usage,
        ),
        (
            "key",
            provide("401 Unauthorized", key).await,
            Problem::SignIn,
        ),
        (
            "request",
            provide("400 Bad Request", request).await,
            Problem::Agent,
        ),
        (
            "nonsense",
            provide("200 OK", "data: {\"nonsense\": tru\n\n").await,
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
