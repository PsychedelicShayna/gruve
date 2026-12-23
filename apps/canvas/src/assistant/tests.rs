//! The whole conversation against an assistant that is played by the test, over the real protocol.

use std::sync::Mutex;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines, ReadHalf, WriteHalf, duplex, split};
use tokio::sync::broadcast::Receiver;

use super::*;
use crate::voice::Sound;

/// The assistant's side of the connection.
struct Actor {
    input: Lines<BufReader<ReadHalf<DuplexStream>>>,
    output: WriteHalf<DuplexStream>,
}

impl Actor {
    async fn send(&mut self, frame: Value) {
        self.output.write_all(format!("{frame}\n").as_bytes()).await.unwrap();
    }

    async fn receive(&mut self) -> Value {
        let line =
            tokio::time::timeout(Duration::from_secs(5), self.input.next_line()).await.expect("nothing was sent");
        serde_json::from_str(&line.unwrap().expect("the canvas hung up")).unwrap()
    }

    /// Gets ready the way NeoPi does.
    async fn greet(&mut self) {
        self.send(json!({"type": "ready"})).await;
        for expected in ["set_host_tools", "set_event_filter"] {
            let command = self.receive().await;
            assert_eq!(command["type"], expected);
            self.send(json!({"type": "response", "id": command["id"], "success": true})).await;
        }
    }

    async fn update(&mut self, block: usize, update: Value) {
        let mut update = update;
        update["contentIndex"] = json!(block);
        self.send(json!({"type": "message_update", "messageId": "m", "assistantMessageEvent": update})).await;
    }

    async fn finish(&mut self, prompt: &Value) {
        self.send(json!({"type": "prompt_result", "id": prompt["id"], "status": "completed"})).await;
    }
}

fn start() -> (Arc<Hub>, Assistant, Actor, Receiver<Arc<str>>) {
    start_with(|_| None)
}

fn start_with(voice: impl FnOnce(&Arc<Hub>) -> Option<Arc<Voice>>) -> (Arc<Hub>, Assistant, Actor, Receiver<Arc<str>>) {
    let hub = Arc::new(Hub::open(None).unwrap());
    let (canvas, actor) = duplex(1 << 16);
    let (read, write) = split(canvas);
    let connection = Mutex::new(Some(NeoPi::over(BufReader::new(read), write)));
    let viewport = hub.watch().1;
    let connect = move || connection.lock().unwrap().take().ok_or_else(|| anyhow::anyhow!("it is gone"));
    let assistant = Assistant::with(hub.clone(), voice(&hub), connect);
    let (read, output) = split(actor);
    (hub, assistant, Actor { input: BufReader::new(read).lines(), output }, viewport)
}

fn say(text: &str) -> Utterance {
    Utterance { text: text.into(), pointed: vec![] }
}

/// Skips to the next message of this type.
async fn see(viewport: &mut Receiver<Arc<str>>, kind: &str) -> Value {
    loop {
        let message =
            tokio::time::timeout(Duration::from_secs(5), viewport.recv()).await.expect("the viewport saw nothing");
        let message: Value = serde_json::from_str(&message.unwrap()).unwrap();
        if message["type"] == kind {
            return message;
        }
    }
}

const EDITS: &str =
    r#"{"edits":[{"op":"open","surface":"s","module":"board"},{"kind":"note","id":"a","text":"Hello"}]}"#;

#[tokio::test]
async fn words_become_speech_and_paint() {
    let (hub, assistant, mut actor, mut viewport) = start();
    actor.greet().await;
    assistant.say(say("  Put hello on a board "));
    assert_eq!(see(&mut viewport, "heard").await["text"], "Put hello on a board");
    let prompt = actor.receive().await;
    assert_eq!(prompt["message"], "The person says: Put hello on a board");

    actor.update(0, json!({"type": "text_delta", "delta": "Here "})).await;
    actor.update(0, json!({"type": "text_delta", "delta": "it is."})).await;
    actor.update(0, json!({"type": "text_end"})).await;
    assert_eq!(see(&mut viewport, "say").await["text"], "Here ");
    assert_eq!(see(&mut viewport, "say").await["text"], "Here it is.");
    assert_eq!(see(&mut viewport, "say").await["done"], true);

    // The note shows while the call is still being written.
    actor.update(1, json!({"type": "toolcall_start", "block": {"name": "canvas_paint"}})).await;
    actor.update(1, json!({"type": "toolcall_delta", "delta": &EDITS[..EDITS.len() - 2]})).await;
    assert_eq!(see(&mut viewport, "stage").await["shown"][0]["scene"]["nodes"][0]["thing"], "a");
    assert!(hub.stage().surfaces.is_empty());

    let arguments: Value = serde_json::from_str(EDITS).unwrap();
    actor.send(json!({"type": "host_tool_call", "id": "c", "toolName": "canvas_paint", "arguments": arguments})).await;
    let answer = actor.receive().await;
    assert_eq!((&answer["id"], &answer["isError"]), (&json!("c"), &json!(false)));
    assert_eq!(answer["result"]["content"][0]["text"], "Done. New: #1 a.");
    assert_eq!(hub.stage().current().unwrap().things.len(), 1);
    actor.finish(&prompt).await;
    while see(&mut viewport, "mood").await["mood"] != "idle" {}
}

#[tokio::test]
async fn the_assistant_hears_what_the_person_did_and_pointed_at() {
    let (hub, assistant, mut actor, _viewport) = start();
    actor.greet().await;
    assistant.say(say("hello"));
    let prompt = actor.receive().await;
    let arguments: Value = serde_json::from_str(EDITS).unwrap();
    actor.send(json!({"type": "host_tool_call", "id": "c", "toolName": "canvas_paint", "arguments": arguments})).await;
    actor.receive().await;
    actor.finish(&prompt).await;

    hub.gesture("s", "a", modules::Gesture::Move([300.0, 0.0]), false).unwrap();
    let pointed = ["a", "gone"].map(|id| Pointed { surface: "s".into(), id: id.into(), part: None }).into();
    assistant.say(Utterance { text: "make this one red".into(), pointed });
    assert_eq!(
        actor.receive().await["message"],
        "[canvas]\nThe person moved #1 `a` on `s` to [300,0].\nThe person points at #1 `a` on `s`.\n[/canvas]\n\
         The person says: make this one red"
    );
}

#[tokio::test]
async fn a_wrong_call_is_explained_to_the_assistant() {
    let (_hub, assistant, mut actor, _viewport) = start();
    actor.greet().await;
    assistant.say(say("hello"));
    actor.receive().await;
    for (tool, arguments, problem) in [
        ("canvas_paint", json!({"edits": [{"op": "remove", "id": "a"}]}), "nothing is open yet"),
        ("canvas_paint", json!({}), "must be a list"),
        ("canvas_look", json!({"surface": "x"}), "no surface `x`"),
        ("other", json!({}), "no tool `other`"),
    ] {
        actor.send(json!({"type": "host_tool_call", "id": "c", "toolName": tool, "arguments": arguments})).await;
        let answer = actor.receive().await;
        assert_eq!(answer["isError"], true);
        assert!(answer["result"]["content"][0]["text"].as_str().unwrap().contains(problem), "{answer}");
    }
}

#[tokio::test]
async fn stopping_aborts_the_answer_and_takes_back_the_draft() {
    let (_hub, assistant, mut actor, mut viewport) = start();
    actor.greet().await;
    assistant.say(say("draw"));
    let prompt = actor.receive().await;
    actor.update(0, json!({"type": "toolcall_start", "block": {"name": "canvas_paint"}})).await;
    actor.update(0, json!({"type": "toolcall_delta", "delta": &EDITS[..EDITS.len() - 2]})).await;
    assert_eq!(see(&mut viewport, "stage").await["shown"].as_array().unwrap().len(), 1);
    assistant.say(say("Stop!"));
    assert_eq!(actor.receive().await["type"], "abort");
    assert!(see(&mut viewport, "stage").await["shown"].as_array().unwrap().is_empty());
    actor.finish(&prompt).await;
    while see(&mut viewport, "mood").await["mood"] != "idle" {}
}

#[tokio::test]
async fn instant_words_never_reach_the_assistant() {
    let (hub, assistant, mut actor, mut viewport) = start();
    actor.greet().await;
    hub.edit(&[json!({"op": "open", "surface": "s", "module": "board"})]).unwrap();
    assistant.say(say("Undo that."));
    assistant.say(say("show the numbers"));
    assert_eq!(see(&mut viewport, "do").await["what"], "numbers");
    assert!(hub.stage().surfaces.is_empty());
    assistant.say(say("hello"));
    assert!(actor.receive().await["message"].as_str().unwrap().ends_with("hello"));
}

#[tokio::test]
async fn a_failure_is_shown_and_a_lost_assistant_is_missed_only_when_needed() {
    let (_hub, assistant, mut actor, mut viewport) = start();
    actor.greet().await;
    assistant.say(say("hello"));
    let prompt = actor.receive().await;
    let failure =
        json!({"type": "prompt_result", "id": prompt["id"], "status": "error", "error": {"message": "No credit"}});
    actor.send(failure).await;
    assert_eq!(see(&mut viewport, "problem").await["text"], "No credit");
    drop(actor);
    assert!(see(&mut viewport, "problem").await["text"].as_str().unwrap().contains("stopped"));
    assistant.say(say("are you there"));
    assert_eq!(see(&mut viewport, "problem").await["text"], "The assistant could not start: it is gone");
}

/// The sentences a viewport hears, until the voice is told to be quiet.
async fn hear(heard: &mut mpsc::UnboundedReceiver<Sound>) -> Vec<String> {
    let mut sentences = vec![];
    loop {
        match tokio::time::timeout(Duration::from_secs(10), heard.recv()).await.expect("nothing was heard").unwrap() {
            Sound::Begins(sentence) => sentences.push(sentence.text),
            Sound::Hush => return sentences,
            _ => {}
        }
    }
}

#[tokio::test]
async fn sentences_are_said_as_soon_as_they_are_written_until_the_person_speaks() {
    let (ear, mut heard) = mpsc::unbounded_channel();
    let silent = r"echo READY; while read -r line; do printf '\000\000\000\000'; done";
    let (_hub, assistant, mut actor, mut viewport) = start_with(|hub| {
        let voice = Voice::start(hub.clone(), ["sh", "-c", silent].map(String::from).into());
        voice.listen(&ear);
        Some(Arc::new(voice))
    });
    actor.greet().await;
    assistant.say(say("hello"));
    assert!(hear(&mut heard).await.is_empty());
    let prompt = actor.receive().await;
    actor.update(0, json!({"type": "text_delta", "delta": "Here it is. And th"})).await;
    let first = heard.recv().await;
    assert!(matches!(&first, Some(Sound::Begins(sentence)) if sentence.text == "Here it is."), "{first:?}");

    assistant.say(say("no wait"));
    assert!(hear(&mut heard).await.is_empty());
    let second = actor.receive().await;
    // What was already on its way is shown, but not said over the person's words.
    actor.update(0, json!({"type": "text_delta", "delta": "is too. "})).await;
    actor.update(0, json!({"type": "text_end"})).await;
    actor.finish(&prompt).await;
    while see(&mut viewport, "say").await["text"] != "Here it is. And this too. " {}
    actor.update(1, json!({"type": "text_delta", "delta": "All right"})).await;
    actor.update(1, json!({"type": "text_end"})).await;
    let next = loop {
        match heard.recv().await.unwrap() {
            Sound::Begins(sentence) => break sentence.text,
            other => assert_eq!(other, Sound::Ends),
        }
    };
    assert_eq!(next, "All right");
    actor.update(2, json!({"type": "text_delta", "delta": "Now"})).await;
    while see(&mut viewport, "say").await["text"] != "Now" {}

    assistant.stop();
    assert!(hear(&mut heard).await.is_empty());
    actor.update(2, json!({"type": "text_delta", "delta": " more. And more. "})).await;
    actor.finish(&second).await;
    while see(&mut viewport, "mood").await["mood"] != "idle" {}
    assistant.stop();
    assert!(hear(&mut heard).await.is_empty());
}
