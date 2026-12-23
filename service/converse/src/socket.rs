//! The socket of a conversation, one JSON object per line in both directions.
//!
//! | A client writes | and receives |
//! |---|---|
//! | `{"subscribe":true,"after":null}` | a snapshot, and then every event |
//! | `{"event":{"type":"typed","text":"…"}}` | `{"v":1,"seq":41}`, the number of that event |
//!
//! A client can only send what a person does. Everything else is for GRUVE's own parts to say.

use std::io;

use gruve_events::{Event, Subscribe, VERSION};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::unix::OwnedWriteHalf;
use tokio::net::{UnixListener, UnixStream};

use crate::{Handle, Subscription};

#[derive(Deserialize)]
#[serde(untagged)]
enum Request {
    Subscribe(Subscribe),
    Tell { event: Event },
}

fn comes_from_a_person(event: &Event) -> bool {
    matches!(
        event,
        Event::Typed { .. } | Event::User { .. } | Event::KeptChosen { .. }
    )
}

async fn write_line(output: &mut OwnedWriteHalf, line: &impl Serialize) -> io::Result<()> {
    let mut line = serde_json::to_vec(line)?;
    line.push(b'\n');
    output.write_all(&line).await
}

async fn pass_on(mut subscription: Subscription, output: &mut OwnedWriteHalf) -> io::Result<()> {
    while let Some(line) = subscription.next().await {
        write_line(output, &line).await?;
    }
    Ok(())
}

async fn attend(client: UnixStream, handle: Handle) -> io::Result<()> {
    let (input, mut output) = client.into_split();
    let mut requests = BufReader::new(input).lines();

    while let Some(request) = requests.next_line().await? {
        let refusal = match serde_json::from_str(&request) {
            Ok(Request::Subscribe(Subscribe { after, .. })) => {
                let Some(subscription) = handle.subscribe(after).await else {
                    return Ok(());
                };
                // Its input may be closed already, because it has nothing more to say. Only a
                // failed write tells that it is gone.
                return pass_on(subscription, &mut output).await;
            }
            Ok(Request::Tell { event }) if comes_from_a_person(&event) => {
                let Some(seq) = handle.tell(event).await else {
                    return Ok(());
                };
                write_line(&mut output, &json!({"v": VERSION, "seq": seq})).await?;
                continue;
            }
            Ok(Request::Tell { .. }) => {
                "only typed, user and kept.chosen can be sent here".to_owned()
            }
            Err(why) => format!("not a request: {why}"),
        };
        write_line(&mut output, &json!({"v": VERSION, "error": refusal})).await?;
    }
    Ok(())
}

/// Attends to every client. It never ends by itself.
pub async fn serve(listener: UnixListener, handle: Handle) {
    loop {
        match listener.accept().await {
            Ok((client, _)) => {
                let handle = handle.clone();
                tokio::spawn(async move {
                    // A client that goes away in the middle is no problem of ours.
                    let _ = attend(client, handle).await;
                });
            }
            Err(why) => {
                eprintln!("gruve-converse: the socket: {why}");
                // Out of file descriptors, most likely. They come back when clients leave.
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            }
        }
    }
}
