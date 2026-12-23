//! Plays the part of NeoPi: reads the commands and writes the frames.

use std::time::Duration;

use gruve_events::Event;
use gruve_neopi::{Assistant, Conversation, Heard, NeoPi};
use serde_json::{Value, json};
use tokio::io::{
    AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines, ReadHalf, WriteHalf, duplex,
    split,
};
use tokio::time::timeout;

pub struct Script {
    commands: Lines<BufReader<ReadHalf<DuplexStream>>>,
    frames: WriteHalf<DuplexStream>,
}

impl Script {
    pub async fn say(&mut self, frame: Value) {
        self.say_line(&frame.to_string()).await;
    }

    pub async fn say_line(&mut self, line: &str) {
        self.say_bytes(format!("{line}\n").as_bytes()).await;
    }

    pub async fn say_bytes(&mut self, bytes: &[u8]) {
        self.frames.write_all(bytes).await.unwrap();
    }

    /// The next command that arrives.
    pub async fn hear(&mut self) -> Value {
        serde_json::from_str(&self.commands.next_line().await.unwrap().unwrap()).unwrap()
    }

    /// Hears a command and says that it went well.
    pub async fn grant(&mut self, kind: &str, data: Value) -> Value {
        let command = self.hear().await;
        assert_eq!(command["type"], kind);
        self.say(json!({
            "id": command["id"], "type": "response", "command": kind, "success": true, "data": data,
        }))
        .await;
        command
    }

    /// Everything up to the first prompt. Returns the tools and the event filter.
    pub async fn greet(&mut self) -> (Value, Value) {
        self.say(json!({
            "type": "ready", "supportedProtocolVersions": [1, 2],
            "capabilities": ["background_jobs", "abort_and_restore_queue"],
        }))
        .await;
        self.grant("negotiate_protocol", json!({"protocolVersion": 2}))
            .await;
        // Frames that nobody asked for arrive in between.
        self.say(json!({"type": "available_commands_update", "commands": []}))
            .await;
        let tools = self.grant("set_host_tools", json!({"toolNames": []})).await;
        let filter = self
            .grant("set_event_filter", json!({"messageUpdates": "delta"}))
            .await;
        (tools, filter)
    }

    pub async fn end(mut self) {
        self.frames.shutdown().await.unwrap();
    }
}

/// NeoPi and the script that stands behind it.
pub fn neopi() -> (NeoPi, Script) {
    let (ours, theirs) = duplex(1 << 22);
    let (output, input) = split(ours);
    let (commands, frames) = split(theirs);
    let script = Script {
        commands: BufReader::new(commands).lines(),
        frames,
    };
    (NeoPi::over(BufReader::new(output), input), script)
}

/// An assistant that has been greeted and has said so.
pub async fn assistant(conversation: Option<Conversation>) -> (Assistant, Script) {
    let (neopi, mut script) = neopi();
    let has_conversation = conversation.is_some();
    let greeting = async {
        script.greet().await;
        if has_conversation {
            script
                .grant("get_state", json!({"sessionFile": "/nowhere/first.jsonl"}))
                .await;
        }
    };
    let (assistant, ()) = tokio::join!(Assistant::start(neopi, conversation, 1), greeting);
    let mut assistant = assistant.unwrap();
    assert_eq!(assistant.next().await.unwrap().event, Event::AgentUp);
    (assistant, script)
}

/// What the assistant reports until it falls silent, without its signs of life.
pub async fn hear_all(assistant: &mut Assistant) -> Vec<Event> {
    let mut events = vec![];
    while let Ok(Some(Heard { event, .. })) =
        timeout(Duration::from_millis(50), assistant.next()).await
    {
        if event != Event::AgentAlive {
            events.push(event);
        }
    }
    events
}
