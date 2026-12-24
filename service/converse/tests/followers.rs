//! Following a conversation, directly and over its socket.

mod common;

use common::{begin, read_snapshot};
use gruve_converse::serve;
use gruve_events::{Event, Line};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{UnixListener, UnixStream};

/// How far a subscriber may fall behind.
const KEPT: u64 = 256;
const TOO_MANY: u64 = KEPT + 44;

#[tokio::test(start_paused = true)]
async fn after_a_number_come_the_events_since_then() {
    let world = begin().await;
    for _ in 0..5 {
        world.tell(Event::AgentAlive).await;
    }

    let mut events = world.handle.subscribe(Some(2)).await.unwrap();
    assert_eq!(read_snapshot(&mut events).await.seq, 5);
    world.tell(Event::AgentUp).await;
    for expected in 3..=6 {
        let Some(Line::Event(envelope)) = events.next().await else {
            panic!("no event {expected}")
        };
        assert_eq!(envelope.seq, expected);
    }
}

#[tokio::test(start_paused = true)]
async fn a_number_too_long_ago_gives_only_the_snapshot() {
    let world = begin().await;
    for _ in 0..TOO_MANY {
        world.tell(Event::AgentAlive).await;
    }

    let oldest = TOO_MANY - KEPT + 1;
    let mut events = world.handle.subscribe(Some(oldest - 1)).await.unwrap();
    read_snapshot(&mut events).await;
    let line = events.next().await;
    assert!(
        matches!(&line, Some(Line::Event(envelope)) if envelope.seq == oldest),
        "{line:?}"
    );

    let mut events = world.handle.subscribe(Some(oldest - 2)).await.unwrap();
    assert_eq!(read_snapshot(&mut events).await.seq, TOO_MANY);
    let next = world.tell(Event::AgentAlive).await;
    let line = events.next().await;
    assert!(
        matches!(&line, Some(Line::Event(envelope)) if envelope.seq == next),
        "{line:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn who_falls_behind_gets_a_new_snapshot() {
    let mut world = begin().await;
    for _ in 0..TOO_MANY {
        world.tell(Event::AgentAlive).await;
    }

    assert_eq!(read_snapshot(&mut world.events).await.seq, TOO_MANY);
    world.tell(Event::AgentAlive).await;
    assert_eq!(world.next().await.seq, TOO_MANY + 1);
}

#[tokio::test(start_paused = true)]
async fn who_falls_behind_can_stop_waiting_for_the_snapshot() {
    let mut world = begin().await;
    for _ in 0..TOO_MANY {
        world.tell(Event::AgentAlive).await;
    }

    // One look, before the conversation has had time to answer.
    tokio::select! {
        biased;
        line = world.events.next() => panic!("too early: {line:?}"),
        () = std::future::ready(()) => {}
    }
    assert_eq!(read_snapshot(&mut world.events).await.seq, TOO_MANY);
}

#[tokio::test(start_paused = true)]
async fn who_is_behind_at_the_end_still_learns_how_it_ended() {
    let mut world = begin().await;
    for _ in 0..TOO_MANY {
        world.tell(Event::AgentAlive).await;
    }
    world.handle.end().await;
    assert_eq!(world.handle.tell(Event::AgentAlive).await, None);

    assert_eq!(read_snapshot(&mut world.events).await.seq, TOO_MANY);
    assert_eq!(world.events.next().await, None);
}

struct Client {
    lines: Lines<BufReader<OwnedReadHalf>>,
    requests: OwnedWriteHalf,
}

impl Client {
    async fn ask(&mut self, request: Value) -> Value {
        self.requests
            .write_all(format!("{request}\n").as_bytes())
            .await
            .unwrap();
        self.read().await
    }

    async fn read(&mut self) -> Value {
        serde_json::from_str(&self.lines.next_line().await.unwrap().unwrap()).unwrap()
    }
}

#[tokio::test]
async fn the_socket_takes_orders_and_shows_events() {
    let world = begin().await;
    let path = world.folder.path().join("converse.sock");
    tokio::spawn(serve(
        UnixListener::bind(&path).unwrap(),
        world.handle.clone(),
    ));
    let (output, requests) = UnixStream::connect(&path).await.unwrap().into_split();
    let mut client = Client {
        lines: BufReader::new(output).lines(),
        requests,
    };

    let sent = json!({"event": {"type": "typed", "text": "What time is it?"}});
    assert_eq!(client.ask(sent).await, json!({"v": 1, "seq": 1}));

    let forged = json!({"event": {"type": "agent.up"}});
    let refused = "only typed, user, kept.chosen and key.talk can be sent here";
    assert_eq!(client.ask(forged).await, json!({"v": 1, "error": refused}));
    let nonsense = client.ask(json!({"please": true})).await;
    assert!(nonsense["error"].is_string(), "{nonsense}");

    let no = client.ask(json!({"subscribe": false})).await;
    assert!(no["error"].is_string(), "{no}");

    let snapshot = client.ask(json!({"subscribe": true, "after": 0})).await;
    assert_eq!(snapshot["snapshot"]["ear"], "off");
    // It has nothing more to say, but goes on listening.
    client.requests.shutdown().await.unwrap();
    let first = client.read().await;
    assert_eq!(first["seq"], 1);
    assert_eq!(first["event"]["type"], "typed");

    let last = world.type_in("And now?").await;
    for seq in 2..=last {
        assert_eq!(client.read().await["seq"], seq);
    }
}

#[tokio::test]
async fn the_socket_can_end_the_conversation() {
    let mut world = begin().await;
    let path = world.folder.path().join("converse.sock");
    tokio::spawn(serve(
        UnixListener::bind(&path).unwrap(),
        world.handle.clone(),
    ));
    let mut client = UnixStream::connect(&path).await.unwrap();
    client.write_all(b"{\"end\":true}\n").await.unwrap();
    assert_eq!(world.events.next().await, None);
    // This connection is closed too, although this program goes on.
    let mut rest = String::new();
    client.read_to_string(&mut rest).await.unwrap();
    assert_eq!(rest, "");
}
