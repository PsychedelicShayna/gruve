//! How NeoPi gets through a lost connection.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use gruve_events::{Event, Problem, PromptId};
use gruve_neopi::{Assistant, Delivery};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::time::timeout;

use crate::provider::{ANSWER, launch, provide_on};

/// An assistant that has a prompt, and a provider that nobody can reach. Returns its address.
async fn ask_without_connection(folder: &TempDir) -> (Assistant, SocketAddr) {
    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = closed.local_addr().unwrap();
    drop(closed);

    let launch = launch(folder.path(), address.port(), "", true);
    let mut assistant = Assistant::launch(&launch, 1).await.unwrap();
    ask(&mut assistant, PromptId(1)).await;
    (assistant, address)
}

async fn ask(assistant: &mut Assistant, prompt: PromptId) {
    assistant
        .prompt(prompt, "Hello.", Delivery::Interrupt, 2)
        .await
        .unwrap();
}

/// The next event that is not just a sign of life.
async fn hear(assistant: &mut Assistant) -> Event {
    let search = async {
        loop {
            match assistant.next().await.expect("it ended").event {
                Event::AgentAlive => {}
                event => return event,
            }
        }
    };
    timeout(Duration::from_secs(90), search).await.unwrap()
}

/// What happens until the prompt is done, without the retries, and how many of those there were.
async fn hear_turn(assistant: &mut Assistant) -> (Vec<Event>, usize) {
    let mut events = vec![];
    let mut retries = 0;
    loop {
        match hear(assistant).await {
            Event::AgentUp => {}
            Event::AgentRetry { .. } => retries += 1,
            event @ Event::PromptDone { .. } => {
                events.push(event);
                return (events, retries);
            }
            event => events.push(event),
        }
    }
}

fn turn(prompt: PromptId, text: &str, error: Option<Problem>) -> Vec<Event> {
    vec![
        Event::PromptAccepted { prompt },
        Event::TurnStarted,
        Event::TurnEnded {
            text: text.to_owned(),
            error,
        },
        Event::PromptDone {
            prompt,
            error,
            aborted: false,
        },
    ]
}

#[tokio::test]
#[ignore = "starts the real NeoPi"]
async fn a_lost_connection_is_given_up_and_the_next_order_works() {
    let folder = tempfile::tempdir().unwrap();
    let start = Instant::now();
    let (mut assistant, address) = ask_without_connection(&folder).await;

    let (events, retries) = hear_turn(&mut assistant).await;
    println!("given up after {:?}", start.elapsed());
    assert_eq!(events, turn(PromptId(1), "", Some(Problem::Network)));
    // The person's settings say nine.
    assert_eq!(retries, 2);

    let listener = TcpListener::bind(address).await.unwrap();
    let _requests = provide_on(listener, "200 OK", ANSWER);
    ask(&mut assistant, PromptId(2)).await;
    let (events, retries) = hear_turn(&mut assistant).await;
    assert_eq!(events, turn(PromptId(2), "Hello.", None));
    assert_eq!(retries, 0);
}

#[tokio::test]
#[ignore = "starts the real NeoPi"]
async fn a_short_interruption_is_survived() {
    let folder = tempfile::tempdir().unwrap();
    let start = Instant::now();
    let (mut assistant, address) = ask_without_connection(&folder).await;
    while !matches!(hear(&mut assistant).await, Event::AgentRetry { .. }) {}

    let listener = TcpListener::bind(address).await.unwrap();
    let _requests = provide_on(listener, "200 OK", ANSWER);
    let (events, _) = hear_turn(&mut assistant).await;
    println!("answered after {:?}", start.elapsed());
    // The turn has already begun.
    assert_eq!(events, turn(PromptId(1), "Hello.", None)[2..]);
}
