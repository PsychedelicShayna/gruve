//! The socket of a conversation, one JSON object per line in both directions.
//!
//! | A client writes | and receives |
//! |---|---|
//! | `{"subscribe":true,"after":null}` | a snapshot, and then every event |
//! | `{"event":{"type":"typed","text":"…"}}` | `{"v":1,"seq":41}`, the number of that event |
//! | `{"status":true}` | `{"v":1,"status":{…}}`, for the commands `status` and `kept` |
//! | `{"live":"start"}` | `{"v":1,"accepted":true}`. Also stop, mute and unmute. Read status.live for completion. |
//! | `{"live_control":{"action":"speech","muted":true}}` | `{"v":1,"result":{"speech_muted":true}}` once the frontend is silent. It keeps listening. |
//! | `{"watch_live":true}` | `{"v":1,"live":{…}}` on connection and each change, without conversation history |
//! | `{"live_preview":"buffer"}` | Current call text, then replacements or reset. The "overlay" variant combines it with the display stream. |
//! | `{"conversations":true}` | `{"v":1,"conversations":[…]}`, the open one first, with both assistants' session IDs |
//! | `{"conversation":{"action":"open","which":"tax form"}}` | `{"v":1,"result":{"text":"…"}}`. Also new, rename and stay. It refuses while something is under way, unless `after_turn` asks it to wait for that. |
//! | `{"end":true}` | nothing. The connection closes when the conversation has ended |
//!
//! A client can only send what a person does. Everything else is for GRUVE's own parts to say.

use std::io;
use std::time::Duration;

use gruve_events::{Event, Line, Subscribe, VERSION};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Interest};
use tokio::net::unix::OwnedWriteHalf;
use tokio::net::{UnixListener, UnixStream};
use tokio::time::{sleep, timeout};

use crate::complain::complain;
use crate::{Handle, NotKept, Subscription};

/// How often a silent conversation looks whether its followers are still there.
const CHECK_EVERY: Duration = Duration::from_secs(30);

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Preview {
    Overlay,
    Buffer,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Request {
    Subscribe(Subscribe),
    Tell {
        event: Event,
    },
    Status {
        status: bool,
    },
    Live {
        live: crate::LiveCommand,
    },
    WatchLive {
        watch_live: bool,
    },
    Preview {
        live_preview: Preview,
    },
    Control {
        live_control: crate::live::Control,
    },
    Conversations {
        conversations: bool,
    },
    Conversation {
        conversation: crate::conversation::Change,
    },
    End {
        end: bool,
    },
}

/// `kept.chosen` does as well, and is looked at before it is taken.
fn comes_from_a_person(event: &Event) -> bool {
    matches!(
        event,
        Event::Typed { .. } | Event::User { .. } | Event::KeyTalk { .. }
    )
}

async fn write_line(output: &mut OwnedWriteHalf, line: &impl Serialize) -> io::Result<()> {
    let mut line = serde_json::to_vec(line)?;
    line.push(b'\n');
    output.write_all(&line).await
}

async fn pass_on(mut subscription: Subscription, output: &mut OwnedWriteHalf) -> io::Result<()> {
    loop {
        match timeout(CHECK_EVERY, subscription.next()).await {
            Ok(Some(line)) => write_line(output, &line).await?,
            Ok(None) => return Ok(()),
            // A follower may close its own direction, because it has nothing more to say. This
            // is only about one that has closed both.
            Err(_) if output.ready(Interest::WRITABLE).await?.is_write_closed() => return Ok(()),
            Err(_) => {}
        }
    }
}

async fn attend(client: UnixStream, handle: Handle) -> io::Result<()> {
    let (input, mut output) = client.into_split();
    let mut requests = BufReader::new(input).lines();

    while let Some(request) = requests.next_line().await? {
        let refusal = match serde_json::from_str(&request) {
            Ok(Request::Subscribe(Subscribe {
                subscribe: true,
                after,
            })) => {
                let Some(subscription) = handle.subscribe(after).await else {
                    return Ok(());
                };
                return pass_on(subscription, &mut output).await;
            }
            Ok(Request::Tell {
                event: Event::KeptChosen { utt, send },
            }) => match handle.choose_kept(utt, send).await {
                None => return Ok(()),
                Some(Err(NotKept(utt))) => format!("order {} is not kept", utt.0),
                Some(Ok(seq)) => {
                    write_line(&mut output, &json!({"v": VERSION, "seq": seq})).await?;
                    continue;
                }
            },
            Ok(Request::Tell { event }) if comes_from_a_person(&event) => {
                match handle.deliver(event).await {
                    None => return Ok(()),
                    Some(Err(why)) => why.to_owned(),
                    Some(Ok(seq)) => {
                        write_line(&mut output, &json!({"v": VERSION, "seq": seq})).await?;
                        continue;
                    }
                }
            }
            Ok(Request::Tell { .. }) => {
                "only typed, user, kept.chosen and key.talk can be sent here".to_owned()
            }
            Ok(Request::Preview { live_preview }) => {
                let Some(mut subscription) = handle.preview().await else {
                    return Ok(());
                };
                if matches!(live_preview, Preview::Overlay) {
                    return pass_on(subscription, &mut output).await;
                }
                // The menu never needs the journal, pending orders or unrelated work.
                loop {
                    let line = tokio::select! {
                        _ = requests.next_line() => return Ok(()),
                        line = subscription.next() => line,
                    };
                    let value = match line {
                        Some(Line::Snapshot { snapshot, .. }) => {
                            json!({"turns":snapshot.live_captions})
                        }
                        Some(Line::Event(envelope)) => match envelope.event {
                            Event::LiveCaption {
                                caption: Some(turn),
                            } => json!({"turn":turn}),
                            Event::LiveCaption { caption: None } => json!({"turns":[]}),
                            _ => continue,
                        },
                        None => return Ok(()),
                    };
                    write_line(&mut output, &value).await?;
                }
            }
            Ok(Request::WatchLive { watch_live: true }) => {
                let Some(mut states) = handle.watch_live().await else {
                    return write_line(&mut output, &json!({"v":VERSION,"live":null})).await;
                };
                loop {
                    let data = json!({"v":VERSION,"live":*states.borrow_and_update()});
                    write_line(&mut output, &data).await?;
                    tokio::select! {
                        _ = requests.next_line() => return Ok(()),
                        changed = states.changed() => if changed.is_err() {return Ok(())},
                    }
                }
            }
            Ok(Request::Control { live_control }) => {
                match handle.control_live(live_control).await {
                    None => return Ok(()),
                    Some(Err(why)) => why.to_owned(),
                    Some(Ok(value)) => {
                        write_line(&mut output, &json!({"v":VERSION,"result":value})).await?;
                        continue;
                    }
                }
            }
            Ok(Request::Live { live }) => match handle.live(live).await {
                None => return Ok(()),
                Some(Err(why)) => why.to_owned(),
                Some(Ok(())) => {
                    write_line(&mut output, &json!({"v": VERSION, "accepted": true})).await?;
                    continue;
                }
            },
            Ok(Request::Conversations {
                conversations: true,
            }) => {
                let Some(list) = handle.list_conversations().await else {
                    return Ok(());
                };
                write_line(&mut output, &json!({"v": VERSION, "conversations": list})).await?;
                continue;
            }
            Ok(Request::Conversation { conversation }) => {
                match handle.change_conversation(conversation).await {
                    None => return Ok(()),
                    Some(Err(why)) => why,
                    Some(Ok(value)) => {
                        write_line(&mut output, &json!({"v": VERSION, "result": value})).await?;
                        continue;
                    }
                }
            }
            Ok(Request::Status { status: true }) => {
                let Some(status) = handle.ask_status().await else {
                    return Ok(());
                };
                write_line(&mut output, &json!({"v": VERSION, "status": status})).await?;
                continue;
            }
            Ok(Request::End { end: true }) => {
                handle.end().await;
                return Ok(());
            }
            Ok(
                Request::Subscribe(_)
                | Request::Status { .. }
                | Request::WatchLive { .. }
                | Request::Conversations { .. }
                | Request::End { .. },
            ) => "leave it out instead of sending false".to_owned(),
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
                complain("the socket", why);
                // Out of file descriptors, most likely. They come back when clients leave.
                sleep(Duration::from_secs(1)).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use gruve_journal::Journal;
    use gruve_sound::{Pack, Tape};

    use super::*;
    use crate::{Conversation, Helpers, Speaker};

    #[tokio::test(start_paused = true)]
    async fn a_silent_conversation_notices_who_is_gone() {
        let folder = tempfile::tempdir().unwrap();
        let journal = Journal::open(&folder.path().join("state"), &folder.path().join("run"));
        let launcher = Box::new(|_| Box::pin(async { anyhow::bail!("there is no program") }) as _);
        let listener = Box::new(|| Box::pin(async { anyhow::bail!("there is none") }) as _);
        let speaker = Speaker::on_tape(Pack::built_in(), Tape::default());
        let (conversation, handle) = Conversation::new(
            journal.unwrap(),
            launcher,
            listener,
            None,
            Helpers::default(),
            speaker,
            Vec::new(),
        )
        .unwrap();
        tokio::spawn(conversation.run());

        let (mut client, server) = UnixStream::pair().unwrap();
        let attending = tokio::spawn(attend(server, handle));
        client.write_all(b"{\"subscribe\":true}\n").await.unwrap();
        client.shutdown().await.unwrap();
        let mut lines = BufReader::new(client).lines();
        assert!(lines.next_line().await.unwrap().is_some());

        sleep(CHECK_EVERY * 3).await;
        assert!(!attending.is_finished());
        drop(lines);
        // Time only passes in the test, so the system can be some checks late.
        let ended = timeout(CHECK_EVERY * 100, attending).await;
        ended.unwrap().unwrap().unwrap();
    }
}
