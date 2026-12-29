//! The whole conversation against an assistant that is played by the test, over the real protocol.

use std::slice;
use std::sync::Mutex;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines, ReadHalf, WriteHalf, duplex, split};
use tokio::sync::broadcast::Receiver;

use super::*;
use crate::voice::{Ear, Sound};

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
    let (neopi, actor) = connection();
    let connection = Mutex::new(Some(neopi));
    let viewport = hub.watch().1;
    let connect = move || connection.lock().unwrap().take().ok_or_else(|| anyhow::anyhow!("it is gone"));
    let assistant = Assistant::with(hub.clone(), voice(&hub), connect);
    (hub, assistant, actor, viewport)
}

/// The two ends of a connection.
fn connection() -> (NeoPi, Actor) {
    let (canvas, actor) = duplex(1 << 16);
    let (read, write) = split(canvas);
    let neopi = NeoPi::over(BufReader::new(read), write);
    let (read, output) = split(actor);
    (neopi, Actor { input: BufReader::new(read).lines(), output })
}

fn say(text: &str) -> Utterance {
    Utterance { text: text.into(), pointed: vec![], view: None, early: None }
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
    assert_eq!(prompt["message"], "[canvas]\nThe canvas is empty.\n[/canvas]\nThe person says: Put hello on a board");

    actor.update(0, json!({"type": "text_delta", "delta": "Here "})).await;
    actor.update(0, json!({"type": "text_delta", "delta": "it is."})).await;
    actor.update(0, json!({"type": "text_end", "content": "Here it is!"})).await;
    assert_eq!(see(&mut viewport, "say").await["text"], "Here ");
    assert_eq!(see(&mut viewport, "say").await["text"], "Here it is.");
    // The end has the last word about the text.
    let said = see(&mut viewport, "say").await;
    assert_eq!((&said["text"], &said["done"]), (&json!("Here it is!"), &json!(true)));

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

    hub.gesture(&crate::hub::Hand::default(), "s", "a", modules::Gesture::Move([300.0, 0.0]), false).unwrap();
    let pointed = ["a", "gone"].map(|id| Pointed { surface: "s".into(), id: id.into(), part: None }).into();
    assistant.say(Utterance { pointed, ..say("make this one red") });
    assert_eq!(
        actor.receive().await["message"],
        "[canvas]\nThe person moved #1 `a` on `s` to [300,0].\nThe person sees `s`.\nThe person points at #1 `a` on `s`.\nThe person points at something that is gone.\n[/canvas]\n\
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
        ("canvas_paint", json!({"edits": [{"op": "remove", "id": "a"}]}), "names no surface"),
        ("canvas_paint", json!({"surface": "x", "edits": [{"op": "remove", "id": "a"}]}), "no surface `x`"),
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
async fn a_refused_call_takes_its_draft_with_it() {
    let (hub, assistant, mut actor, mut viewport) = start();
    actor.greet().await;
    for surface in ["b", "a"] {
        hub.edit(&[json!({"op": "open", "surface": surface, "module": "board"})]).unwrap();
    }
    assistant.say(say("clean up"));
    actor.receive().await;
    let text = r#"{"edits":[{"op":"close","surface":"a"},{"op":"tidy"}]}"#;
    actor.update(0, json!({"type": "toolcall_start", "block": {"id": "c", "name": "canvas_paint"}})).await;
    actor.update(0, json!({"type": "toolcall_delta", "delta": text})).await;
    while see(&mut viewport, "stage").await["shown"][0]["id"] != "b" {}
    let arguments: Value = serde_json::from_str(text).unwrap();
    let call = json!({"type": "host_tool_call", "id": "c", "toolCallId": "c", "toolName": "canvas_paint", "arguments": arguments});
    actor.send(call).await;
    assert_eq!(actor.receive().await["isError"], true);
    assert_eq!(see(&mut viewport, "stage").await["shown"][0]["id"], "a");
    assert_eq!(hub.view()[0], "a");
}

#[tokio::test]
async fn stopping_aborts_the_answer_and_takes_back_the_draft() {
    let (hub, assistant, mut actor, mut viewport) = start();
    actor.greet().await;
    assistant.say(say("draw"));
    let prompt = actor.receive().await;
    actor.update(0, json!({"type": "toolcall_start", "block": {"name": "canvas_paint"}})).await;
    actor.update(0, json!({"type": "toolcall_delta", "delta": &EDITS[..EDITS.len() - 2]})).await;
    assert_eq!(see(&mut viewport, "stage").await["shown"].as_array().unwrap().len(), 1);
    assistant.say(say("Stop!"));
    // A plain `abort` would go on with words that were said in the meantime.
    assert_eq!(actor.receive().await["type"], "abort_and_restore_queue");
    assert!(see(&mut viewport, "stage").await["shown"].as_array().unwrap().is_empty());
    // A call that was already on its way comes too late.
    let arguments: Value = serde_json::from_str(EDITS).unwrap();
    actor.send(json!({"type": "host_tool_call", "id": "c", "toolName": "canvas_paint", "arguments": arguments})).await;
    assert_eq!(actor.receive().await["isError"], true);
    assert!(hub.stage().surfaces.is_empty());
    actor.finish(&prompt).await;
    while see(&mut viewport, "mood").await["mood"] != "idle" {}
}

#[tokio::test]
async fn stopping_does_not_wait_for_an_assistant_that_reads_nothing() {
    let ear = Arc::new(Ear::default());
    let (_hub, assistant, mut actor, _viewport) = start_with(|hub| {
        let voice = Voice::start(hub.clone(), ["sh", "-c", "echo READY; cat > /dev/null"].map(String::from).into());
        voice.stand_by(&ear);
        Some(Arc::new(voice))
    });
    actor.greet().await;
    // More than the connection holds, and nobody reads it.
    assistant.say(say(&"long ".repeat(40_000)));
    assistant.stop(Some(ear.clone()));
    let answered = async { while ear.next().await != (Sound::Answer { goes_on: false }) {} };
    tokio::time::timeout(Duration::from_secs(2), answered).await.expect("the stop waits");
    assert!(actor.receive().await["message"].as_str().unwrap().len() > 100_000);
    assert_eq!(actor.receive().await["type"], "abort_and_restore_queue");
}

#[tokio::test]
async fn an_assistant_that_cannot_be_written_to_is_lost_at_once() {
    let hub = Arc::new(Hub::open(None).unwrap());
    let mut viewport = hub.watch().1;
    let ((output, mut says), (input, hears)) = (duplex(1 << 16), duplex(1 << 16));
    let connection = Mutex::new(Some(NeoPi::over(BufReader::new(output), input)));
    let connect = move || connection.lock().unwrap().take().ok_or_else(|| anyhow::anyhow!("it is gone"));
    let assistant = Assistant::with(hub, None, connect);
    let mut hears = BufReader::new(hears).lines();
    says.write_all(b"{\"type\":\"ready\"}\n").await.unwrap();
    for id in ["tools", "events"] {
        hears.next_line().await.unwrap();
        says.write_all(format!("{{\"type\":\"response\",\"id\":\"{id}\",\"success\":true}}\n").as_bytes())
            .await
            .unwrap();
    }
    while see(&mut viewport, "mood").await["mood"] != "idle" {}
    // It still could say something, but nothing reaches it any more.
    drop(hears);
    assistant.say(say("hello"));
    assert!(see(&mut viewport, "problem").await["text"].as_str().unwrap().contains("stopped"));
    assert_eq!(see(&mut viewport, "unsaid").await["text"], "hello");
}

#[tokio::test]
async fn words_that_did_not_reach_a_lost_assistant_come_back() {
    let (hub, assistant, mut actor, mut viewport) = start();
    actor.greet().await;
    hub.edit(&[json!({"op": "open", "surface": "s", "module": "board"})]).unwrap();
    let at = || vec![Pointed { surface: "s".into(), id: "a".into(), part: None }];
    for (words, pointed) in [("draw a house", vec![]), ("make this red", at()), ("and larger", vec![])] {
        assistant.say(Utterance { pointed, ..say(words) });
        actor.receive().await;
    }
    actor.send(json!({"type": "message_start", "message": {"role": "user"}})).await;
    drop(actor);
    // It knew the first, and the others come back in order, with what they were about.
    let back = see(&mut viewport, "unsaid").await;
    assert_eq!((&back["text"], &back["pointed"][0]["id"]), (&json!("make this red"), &json!("a")));
    assert_eq!(back["view"], json!(["s"]));
    assert_eq!(see(&mut viewport, "unsaid").await["text"], "and larger");
}

#[tokio::test]
async fn words_after_a_stop_count_as_soon_as_it_has_stopped() {
    let (_hub, assistant, mut actor, mut viewport) = start();
    actor.greet().await;
    assistant.say(say("draw a house"));
    let first = actor.receive().await;
    actor.send(json!({"type": "message_start", "message": {"role": "user"}})).await;
    assistant.say(say("stop"));
    assistant.say(say("replace it"));
    let stop = actor.receive().await;
    let second = actor.receive().await;
    actor.send(json!({"type": "response", "id": stop["id"], "success": true, "data": {}})).await;
    // The result of what was stopped can come after the next answer has begun.
    actor.send(json!({"type": "message_start", "message": {"role": "user"}})).await;
    actor.update(0, json!({"type": "text_delta", "delta": "With"})).await;
    assert_eq!(see(&mut viewport, "say").await["text"], "With");
    actor.send(json!({"type": "prompt_result", "id": first["id"], "status": "aborted"})).await;
    actor.update(0, json!({"type": "text_delta", "delta": " what?"})).await;
    assert_eq!(see(&mut viewport, "say").await["text"], "With what?");
    assert_ne!(first["id"], second["id"]);
    drop(actor);
    // It had begun to answer these words, so they do not come back.
    while see(&mut viewport, "mood").await["mood"] != "away" {}
    tokio::time::sleep(Duration::from_millis(50)).await;
    while let Ok(message) = viewport.try_recv() {
        assert!(!message.contains("unsaid"), "{message}");
    }
}

#[tokio::test]
async fn words_that_the_assistant_dropped_by_itself_come_back() {
    let (_hub, assistant, mut actor, mut viewport) = start();
    actor.greet().await;
    assistant.say(say("make it red"));
    let prompt = actor.receive().await;
    // A live voice can take over before the assistant has begun with it.
    actor.send(json!({"type": "prompt_result", "id": prompt["id"], "status": "aborted"})).await;
    assert_eq!(see(&mut viewport, "unsaid").await["text"], "make it red");
    // Unless the person stopped it.
    assistant.say(say("make it blue"));
    let prompt = actor.receive().await;
    assistant.say(say("stop"));
    actor.receive().await;
    actor.send(json!({"type": "prompt_result", "id": prompt["id"], "status": "aborted"})).await;
    loop {
        let message: Value = serde_json::from_str(&viewport.recv().await.unwrap()).unwrap();
        assert_ne!(message["type"], "unsaid");
        if message["mood"] == "idle" && viewport.is_empty() {
            break;
        }
    }
}

#[tokio::test]
async fn stopping_while_it_speaks_ends_the_caption() {
    let (_hub, assistant, mut actor, mut viewport) = start();
    actor.greet().await;
    assistant.say(say("hello"));
    let prompt = actor.receive().await;
    actor.update(0, json!({"type": "text_delta", "delta": "Once upon"})).await;
    assert_eq!(see(&mut viewport, "say").await["done"], false);
    assistant.stop(None);
    let said = see(&mut viewport, "say").await;
    assert_eq!((&said["text"], &said["done"]), (&json!("Once upon"), &json!(true)));
    assert_eq!(actor.receive().await["type"], "abort_and_restore_queue");
    // The rest of it is not shown, but the next answer is.
    actor.update(0, json!({"type": "text_delta", "delta": " a time"})).await;
    assistant.say(say("something shorter"));
    let next = actor.receive().await;
    actor.finish(&prompt).await;
    actor.update(1, json!({"type": "text_delta", "delta": "Yes."})).await;
    assert_eq!(see(&mut viewport, "say").await["text"], "Yes.");
    actor.finish(&next).await;
    while see(&mut viewport, "mood").await["mood"] != "idle" {}
}

#[tokio::test]
async fn two_paint_calls_in_one_answer_show_together() {
    let (hub, assistant, mut actor, mut viewport) = start();
    actor.greet().await;
    assistant.say(say("draw"));
    actor.receive().await;
    let more = r#"{"surface":"s","edits":[{"kind":"note","id":"b","text":"More"}]}"#;
    let count = |stage: &Value| stage["shown"][0]["scene"]["nodes"].as_array().map_or(0, Vec::len);
    for (block, call, text, nodes) in [(0, "one", EDITS, 1), (1, "two", more, 2)] {
        actor.update(block, json!({"type": "toolcall_start", "block": {"id": call, "name": "canvas_paint"}})).await;
        actor.update(block, json!({"type": "toolcall_delta", "delta": text})).await;
        assert_eq!(count(&see(&mut viewport, "stage").await), nodes);
    }
    for (call, text) in [("one", EDITS), ("two", more)] {
        let arguments: Value = serde_json::from_str(text).unwrap();
        let frame = json!({"type": "host_tool_call", "id": call, "toolCallId": call, "toolName": "canvas_paint", "arguments": arguments});
        actor.send(frame).await;
        assert_eq!(actor.receive().await["isError"], false);
        // No picture in between lacks the second note, or what points at it would be lost.
        assert_eq!(count(&see(&mut viewport, "stage").await), 2);
        assert_eq!(hub.picture().current().unwrap().things.len(), 2);
    }
}

#[tokio::test]
async fn a_call_without_a_proper_beginning_does_not_turn_the_view() {
    let (hub, assistant, mut actor, mut viewport) = start();
    for surface in ["b", "a"] {
        hub.edit(&[json!({"op": "open", "surface": surface, "module": "board"})]).unwrap();
    }
    actor.greet().await;
    assistant.say(say("show me b"));
    let prompt = actor.receive().await;
    // The first one does not say what it is, the second gets another name, and the third is never announced.
    for (block, start) in [(0, json!({})), (1, json!({"id": "2", "name": "canvas_paint"}))] {
        actor.update(block, json!({"type": "toolcall_start", "block": start})).await;
        actor
            .update(block, json!({"type": "toolcall_delta", "delta": r#"{"edits":[{"op":"show","surfaces":["b"]}]}"#}))
            .await;
        while see(&mut viewport, "stage").await["shown"][0]["id"] != "b" {}
    }
    hub.show(&["a".into()]).unwrap();
    for call in ["one", "two", "three"] {
        let arguments = json!({"edits": [{"op": "show", "surfaces": ["b"]}]});
        let frame = json!({"type": "host_tool_call", "id": call, "toolCallId": call, "toolName": "canvas_paint", "arguments": arguments});
        actor.send(frame).await;
        assert_eq!(actor.receive().await["isError"], false);
        assert_eq!(hub.view()[0], "a", "after {call}");
    }
    actor.finish(&prompt).await;
    while see(&mut viewport, "mood").await["mood"] != "idle" {}
    // What they ask for from now on comes into view again.
    assistant.say(say("now show me b"));
    actor.receive().await;
    let arguments = json!({"edits": [{"op": "show", "surfaces": ["b"]}]});
    actor
        .send(json!({"type": "host_tool_call", "id": "four", "toolName": "canvas_paint", "arguments": arguments}))
        .await;
    actor.receive().await;
    assert_eq!(hub.view()[0], "b");
}

#[tokio::test]
async fn a_finished_call_replaces_its_beginning_whatever_it_was_called() {
    let (hub, assistant, mut actor, mut viewport) = start();
    hub.edit(&[json!({"op": "open", "surface": "s", "module": "board"})]).unwrap();
    actor.greet().await;
    assistant.say(say("hello"));
    actor.receive().await;
    let note = |text: &str| json!({"kind": "note", "text": text, "at": [10, 0.5]});
    // One that looks and does not say so yet, and two that paint, of which the end has not come through.
    actor.update(0, json!({"type": "toolcall_start", "block": {}})).await;
    for (block, text) in [(1, "first"), (2, "second")] {
        let start = json!({"id": format!("early-{block}"), "name": "canvas_paint"});
        actor.update(block, json!({"type": "toolcall_start", "block": start})).await;
        // JavaScript writes the same number in its own way later.
        let delta = format!(r#"{{"surface":"s","edits":[{},"#, note(text)).replace("10", "10.0");
        actor.update(block, json!({"type": "toolcall_delta", "delta": delta})).await;
    }
    let texts = |stage: &Value| {
        let text = stage["shown"][0]["scene"].to_string();
        ["first", "second"].map(|word| text.matches(&format!("\"{word}\"")).count())
    };
    while texts(&see(&mut viewport, "stage").await) != [1, 1] {}
    let mut call = async |tool: &str, arguments: Value| {
        let frame = json!({"type": "host_tool_call", "id": "c", "toolName": tool, "arguments": arguments});
        actor.send(frame).await;
        actor.receive().await["isError"].clone()
    };
    assert_eq!(call("canvas_look", json!({})).await, false);
    let wrong = json!({"surface": "s", "edits": [note("first"), {"op": "?"}]});
    assert_eq!(call("canvas_paint", wrong).await, true);
    assert_eq!(hub.picture().current().unwrap().things.len(), 1);
    assert_eq!(call("canvas_paint", json!({"surface": "s", "edits": [note("second")]})).await, false);
    assert_eq!(hub.picture().current().unwrap().things.len(), 1);
}

#[tokio::test]
async fn words_mean_what_was_in_view_when_they_were_said() {
    let (hub, assistant, mut actor, _viewport) = start();
    for surface in ["b", "a"] {
        let open = json!({"op": "open", "surface": surface, "module": "board"});
        hub.edit(&[open, json!({"kind": "note", "id": "n", "text": surface})]).unwrap();
    }
    // The assistant is still starting.
    assistant.say(say("remove number one"));
    hub.show(&["b".into()]).unwrap();
    actor.greet().await;
    let message = actor.receive().await["message"].as_str().unwrap().to_owned();
    assert!(message.starts_with("[canvas]\nSurface `a`") && message.contains("The person sees `a`."), "{message}");
    let edits = json!([{"op": "remove", "id": "#1"}]);
    for (arguments, refused) in [(json!({"edits": edits}), true), (json!({"surface": "a", "edits": edits}), false)] {
        let call = json!({"type": "host_tool_call", "id": "c", "toolName": "canvas_paint", "arguments": arguments});
        actor.send(call).await;
        assert_eq!(actor.receive().await["isError"], refused);
    }
    let left = |surface: &str| hub.stage().surface(surface).unwrap().things.len();
    assert_eq!((left("a"), left("b")), (0, 1));
    assert_eq!(hub.view()[0], "b");
}

#[tokio::test]
async fn the_viewport_knows_best_what_was_in_view() {
    let (hub, assistant, mut actor, _viewport) = start();
    actor.greet().await;
    let open = |surface| json!({"op": "open", "surface": surface, "module": "board"});
    hub.edit(&[open("a"), json!({"kind": "note", "id": "n", "text": "a"})]).unwrap();
    let view = Some(hub.view());
    // Something else comes into view while the words are on their way.
    hub.edit(&[open("b")]).unwrap();
    assistant.say(Utterance { view, ..say("remove number one") });
    assert!(actor.receive().await["message"].as_str().unwrap().contains("The person sees `a`."));
}

#[tokio::test]
async fn a_prompt_that_is_refused_counts_once_and_its_news_is_told_again() {
    let (hub, assistant, mut actor, mut viewport) = start();
    actor.greet().await;
    hub.edit(&[json!({"op": "open", "surface": "s", "module": "board", "title": "Plan"})]).unwrap();
    assistant.say(say("hello"));
    let prompt = actor.receive().await;
    actor.send(json!({"type": "response", "id": prompt["id"], "success": false, "error": "No key"})).await;
    assert_eq!(see(&mut viewport, "problem").await["text"], "No key");
    assert_eq!(see(&mut viewport, "unsaid").await["text"], "hello");
    assistant.say(say("again"));
    let next = actor.receive().await;
    assert!(next["message"].as_str().unwrap().contains("Plan"));
    // The late report of the first one does not end the second.
    let failure = json!({"type": "prompt_result", "id": prompt["id"], "status": "error"});
    actor.send(failure).await;
    actor.update(0, json!({"type": "text_delta", "delta": "Yes"})).await;
    while see(&mut viewport, "mood").await["mood"] != "speaking" {}
    actor.finish(&next).await;
    assert_eq!(see(&mut viewport, "mood").await["mood"], "idle");
}

#[tokio::test]
async fn news_that_was_withdrawn_with_a_stop_is_told_again() {
    let (hub, assistant, mut actor, _viewport) = start();
    actor.greet().await;
    hub.edit(&[json!({"op": "open", "surface": "s", "module": "board"})]).unwrap();
    assistant.say(say("hello"));
    actor.receive().await;
    hub.edit(&[json!({"kind": "note", "id": "a", "text": "mine"})]).unwrap();
    assistant.say(say("look at this"));
    assert!(actor.receive().await["message"].as_str().unwrap().contains("mine"));
    assistant.stop(None);
    assert_eq!(actor.receive().await["type"], "abort_and_restore_queue");
    assistant.say(say("now"));
    assert!(actor.receive().await["message"].as_str().unwrap().contains("mine"));
}

#[test]
fn instant_words_need_no_assistant() {
    let hub = Hub::open(None).unwrap();
    let mut viewport = hub.watch().1;
    let mut next = || serde_json::from_str::<Value>(&viewport.try_recv().unwrap()).unwrap();
    assert!(at_once(&hub, "show the numbers", &[]));
    assert_eq!(next()["type"], "heard");
    assert_eq!(next()["what"], "numbers");
    hub.edit(&[json!({"op": "open", "surface": "s", "module": "board"})]).unwrap();
    assert!(at_once(&hub, "Undo that.", &[]));
    assert!(hub.stage().surfaces.is_empty());
    assert!(!at_once(&hub, "stop", &[]) && !at_once(&hub, "hello", &[]));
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
    let unsaid = see(&mut viewport, "unsaid").await;
    assert_eq!((&unsaid["text"], &unsaid["view"]), (&json!("are you there"), &json!([])));
}

/// The sentences a viewport hears, until the voice is told to be quiet.
async fn hear(ear: &Ear) -> Vec<String> {
    let mut sentences = vec![];
    loop {
        match tokio::time::timeout(Duration::from_secs(10), ear.next()).await.expect("nothing was heard") {
            Sound::Begins(sentence) => sentences.push(sentence.text),
            Sound::Hush => return sentences,
            _ => {}
        }
    }
}

#[tokio::test]
async fn sentences_are_said_as_soon_as_they_are_written_until_the_person_speaks() {
    let ear = Arc::new(Ear::default());
    let silent = r"echo READY; while read -r line; do printf '\000\000\000\000'; done";
    let (_hub, assistant, mut actor, mut viewport) = start_with(|hub| {
        let voice = Voice::start(hub.clone(), ["sh", "-c", silent].map(String::from).into());
        voice.stand_by(&ear);
        Some(Arc::new(voice))
    });
    let heard = json!({"type": "message_start", "message": {"role": "user"}});
    let sentence = async || loop {
        match tokio::time::timeout(Duration::from_secs(10), ear.next()).await.expect("nothing was heard") {
            Sound::Begins(sentence) => return sentence.text,
            other => assert_ne!(other, Sound::Hush),
        }
    };
    actor.greet().await;
    assistant.say(say("hello"));
    assert!(hear(&ear).await.is_empty());
    let prompt = actor.receive().await;
    actor.send(heard.clone()).await;
    actor.update(0, json!({"type": "text_delta", "delta": "Here it is. And th"})).await;
    assert_eq!(sentence().await, "Here it is.");

    assistant.say(say("no wait"));
    assert!(hear(&ear).await.is_empty());
    let second = actor.receive().await;
    // What still belongs to the old answer is shown, but not said over the person's words.
    actor.update(0, json!({"type": "text_delta", "delta": "is too. "})).await;
    actor.update(0, json!({"type": "text_end", "content": "Here it is. And this too. "})).await;
    actor.update(1, json!({"type": "text_end", "content": "One more thing."})).await;
    let shown = loop {
        let shown = see(&mut viewport, "say").await;
        if shown["text"] == "One more thing." {
            break shown;
        }
    };
    assert_eq!(shown["aloud"], false);
    // From here on it has heard them, although both prompts are answered only at the end.
    actor.send(heard).await;
    actor.update(2, json!({"type": "text_delta", "delta": "All right"})).await;
    actor.update(2, json!({"type": "text_end", "content": "All right"})).await;
    assert_eq!(sentence().await, "All right");
    actor.update(3, json!({"type": "text_delta", "delta": "Now"})).await;
    while see(&mut viewport, "say").await["text"] != "Now" {}

    assistant.stop(None);
    assert!(hear(&ear).await.is_empty());
    actor.update(3, json!({"type": "text_delta", "delta": " more. And more. "})).await;
    actor.finish(&prompt).await;
    actor.finish(&second).await;
    while see(&mut viewport, "mood").await["mood"] != "idle" {}
    assistant.stop(None);
    assert!(hear(&ear).await.is_empty());
}

#[tokio::test]
async fn texts_that_are_still_being_heard_are_kept_for_a_viewport_that_comes_back() {
    // An engine that never gets to the end of a sentence.
    let (hub, assistant, mut actor, mut viewport) = start_with(|hub| {
        Some(Arc::new(Voice::start(hub.clone(), ["sh", "-c", "echo READY; cat > /dev/null"].map(String::from).into())))
    });
    let texts = || -> Vec<Value> {
        hub.said().iter().map(|message| serde_json::from_str::<Value>(message).unwrap()["text"].clone()).collect()
    };
    actor.greet().await;
    assistant.say(say("hello"));
    let prompt = actor.receive().await;
    actor.send(json!({"type": "message_start", "message": {"role": "user"}})).await;
    actor.update(0, json!({"type": "text_end", "content": "One."})).await;
    actor.update(1, json!({"type": "text_delta", "delta": "Tw"})).await;
    actor.update(1, json!({"type": "text_end", "content": "Two."})).await;
    while see(&mut viewport, "say").await["text"] != "Two." {}
    assert_eq!(texts(), ["One.", "Two."]);
    // Nobody will hear those any more.
    assistant.say(say("and now?"));
    actor.receive().await;
    actor.finish(&prompt).await;
    actor.send(json!({"type": "message_start", "message": {"role": "user"}})).await;
    actor.update(2, json!({"type": "text_end", "content": "Three."})).await;
    while see(&mut viewport, "say").await["text"] != "Three." {}
    assert_eq!(texts(), ["Three."]);
}

#[tokio::test]
async fn words_that_were_dropped_do_not_silence_the_next_answer() {
    let ear = Arc::new(Ear::default());
    let silent = r"echo READY; while read -r line; do printf '\000\000\000\000'; done";
    let (_hub, assistant, mut actor, mut viewport) = start_with(|hub| {
        let voice = Voice::start(hub.clone(), ["sh", "-c", silent].map(String::from).into());
        voice.stand_by(&ear);
        Some(Arc::new(voice))
    });
    let heard = json!({"type": "message_start", "message": {"role": "user"}});
    actor.greet().await;
    assistant.say_from(say("first"), Some(ear.clone()));
    // The voice falls silent before the viewport is told so.
    assert!(hear(&ear).await.is_empty());
    assert_eq!(ear.next().await, Sound::Answer { goes_on: false });
    let first = actor.receive().await;
    actor.send(heard.clone()).await;
    actor.update(0, json!({"type": "text_delta", "delta": "One. And"})).await;
    while see(&mut viewport, "say").await["text"] != "One. And" {}
    // The second one is still waiting when everything is stopped.
    assistant.say(say("second"));
    let second = actor.receive().await;
    assistant.stop(None);
    assistant.say(say("third"));
    actor.finish(&first).await;
    actor.finish(&second).await;
    actor.send(heard).await;
    actor.update(1, json!({"type": "text_end", "content": "Three."})).await;
    let shown = loop {
        let shown = see(&mut viewport, "say").await;
        if shown["text"] == "Three." {
            break shown;
        }
    };
    assert_eq!(shown["aloud"], true);
}

#[test]
fn every_edit_gets_the_surface_it_is_for() {
    let edits = [
        json!({"op": "remove", "id": "a"}),
        json!({"op": "set", "surface": "other", "id": "a"}),
        json!({"op": "open", "surface": "new"}),
        json!({"kind": "note", "text": "b"}),
        json!({"op": "show", "surfaces": ["old"]}),
        json!({"op": "tidy"}),
        json!({"op": "close"}),
    ];
    let surfaces = |given| -> Vec<Value> {
        addressed(given, &edits).map(|edit| edit.map_or(json!("refused"), |edit| edit["surface"].clone())).collect()
    };
    let rest = [json!("other"), json!("new"), json!("new"), Value::Null, json!("new"), Value::Null];
    assert_eq!(surfaces(Some("old")), [&[json!("old")], &rest[..]].concat());
    assert_eq!(surfaces(None), [&[json!("refused")], &rest[..]].concat());
}

/// A live conversation between a viewport and an actor, with the first answer already given.
async fn call_up(assistant: &Assistant, actor: &mut Actor) -> (Page, mpsc::Receiver<Arc<str>>) {
    let (page, mut own) = Page::new();
    ring(assistant, &page, &mut own, 7).await;
    assistant.call("the offer".into(), vec![], Caller { page: page.clone(), call: 7 });
    let command = actor.receive().await;
    assert_eq!((&command["type"], &command["sdpOffer"]), (&json!("live_connect"), &json!("the offer")));
    actor.send(json!({"type": "response", "id": command["id"], "success": true, "data": {"voice": "sol", "sdpAnswer": "the answer"}})).await;
    assert_eq!(told(&mut own).await, json!({"type": "live", "is": "answer", "call": 7, "sdp": "the answer"}));
    (page, own)
}

/// A viewport asks for a call and may open its microphone.
async fn ring(assistant: &Assistant, page: &Page, own: &mut mpsc::Receiver<Arc<str>>, call: u64) {
    assistant.ring(Caller { page: page.clone(), call });
    assert_eq!(told(own).await, json!({"type": "live", "is": "go", "call": call}));
}

async fn told(own: &mut mpsc::Receiver<Arc<str>>) -> Value {
    let message = tokio::time::timeout(Duration::from_secs(5), own.recv()).await.expect("the caller was told nothing");
    serde_json::from_str(&message.unwrap()).unwrap()
}

impl Actor {
    async fn transcript(&mut self, role: &str, turn: usize, text: &str, last: bool) {
        self.send(json!({"type": "live_transcript", "role": role, "turn": turn, "text": text, "final": last})).await;
    }

    /// The live voice hands over what the person said.
    async fn delegate(&mut self, text: &str) {
        let content = format!("<realtime_delegation>\n  <input>{text}</input>\n</realtime_delegation>");
        let message = json!({"role": "custom", "customType": "live-delegation", "content": content});
        self.send(json!({"type": "message_start", "message": message})).await;
    }

    async fn end(&mut self) {
        self.send(json!({"type": "agent_end", "messages": [], "isTerminal": true, "yielded": true})).await;
    }

    async fn call_tool(&mut self, tool: &str, arguments: Value) -> (String, bool) {
        self.send(json!({"type": "host_tool_call", "id": "c", "toolName": tool, "arguments": arguments})).await;
        let answer = self.receive().await;
        assert_eq!(answer["type"], "host_tool_result");
        (answer["result"]["content"][0]["text"].as_str().unwrap().into(), answer["isError"] == true)
    }
}

#[tokio::test]
async fn a_live_conversation_shows_what_both_say_and_paints() {
    let (hub, assistant, mut actor, mut viewport) = start();
    actor.greet().await;
    let _call = call_up(&assistant, &mut actor).await;
    actor.transcript("user", 1, "Put hello", false).await;
    let heard = see(&mut viewport, "heard").await;
    assert_eq!((&heard["text"], &heard["live"]), (&json!("Put hello"), &json!("1-1")));
    actor.transcript("user", 1, "Put hello on a board", true).await;
    actor.delegate("Put hello on a board").await;
    while see(&mut viewport, "mood").await["mood"] != "thinking" {}
    // What the assistant writes is told by the live voice, so only that is shown.
    actor.update(0, json!({"type": "text_end", "content": "Written, not said."})).await;
    // It opens a surface, so nothing is missing on an empty canvas.
    let (report, failed) = actor.call_tool(PAINT, serde_json::from_str(EDITS).unwrap()).await;
    assert!(!failed, "{report}");
    assert_eq!(hub.stage().surfaces[0].things.len(), 1);
    actor.transcript("assistant", 2, "There it is.", true).await;
    let said = see(&mut viewport, "say").await;
    assert_eq!((&said["text"], &said["done"], &said["aloud"]), (&json!("There it is."), &json!(true), &json!(false)));
    actor.end().await;
    while see(&mut viewport, "mood").await["mood"] != "idle" {}
}

#[tokio::test]
async fn live_words_learn_what_they_are_about_before_they_change_it() {
    let (hub, assistant, mut actor, mut viewport) = start();
    actor.greet().await;
    hub.edit(serde_json::from_str::<Value>(EDITS).unwrap()["edits"].as_array().unwrap()).unwrap();
    let (caller, mut own) = call_up(&assistant, &mut actor).await;
    let at_a = || vec![Pointed { surface: "s".into(), id: "a".into(), part: None }];
    assistant.point(at_a(), caller.clone());
    // Somebody else's pointing does not count.
    assistant.point(vec![], Page::new().0);
    let red = || json!({"surface": "s", "edits": [{"op": "set", "id": "a", "color": "rose"}]});
    // The point has to arrive first, and a transcript is no proof of that. Its own answer is.
    tokio::time::sleep(Duration::from_millis(50)).await;
    actor.delegate("Make this red").await;
    assert_eq!(told(&mut own).await["is"], "taken");
    // What is going to be refused does not flash up.
    actor.update(1, json!({"type": "toolcall_start", "block": {"id": "x", "name": PAINT}})).await;
    actor.update(1, json!({"type": "toolcall_delta", "delta": red().to_string()})).await;
    let (problem, failed) = actor.call_tool(PAINT, red()).await;
    assert!(failed && problem.contains("The person points at #1 `a` on `s`."), "{problem}");
    assert!(problem.contains("text:\"Hello\""), "{problem}");
    assert!(hub.stage().surface("s").unwrap().thing("a").unwrap().props.get("color").is_none());
    let (report, failed) = actor.call_tool(PAINT, red()).await;
    assert!(!failed && !report.contains("[canvas]"), "{report}");
    actor.end().await;
    while see(&mut viewport, "mood").await["mood"] != "idle" {}

    // Nothing has changed since, so the next words can be carried out at once.
    actor.delegate("And now blue").await;
    let (report, failed) = actor.call_tool(PAINT, red()).await;
    assert!(!failed, "{report}");
    actor.end().await;
    while see(&mut viewport, "mood").await["mood"] != "idle" {}

    // Looking tells it as well, and once is enough.
    assistant.point(at_a(), caller);
    tokio::time::sleep(Duration::from_millis(50)).await;
    actor.delegate("What is this?").await;
    let (seen, _) = actor.call_tool(LOOK, json!({})).await;
    assert!(seen.contains("points at #1 `a`") && seen.contains("text:\"Hello\""), "{seen}");
    assert!(!actor.call_tool(PAINT, red()).await.1);
}

#[tokio::test]
async fn live_commands_are_carried_out_once() {
    let (hub, assistant, mut actor, mut viewport) = start();
    actor.greet().await;
    hub.edit(&[json!({"op": "open", "surface": "s", "module": "board"})]).unwrap();
    hub.edit(&[json!({"op": "put", "surface": "s", "kind": "note", "text": "one"})]).unwrap();
    hub.edit(&[json!({"op": "put", "surface": "s", "kind": "note", "text": "two"})]).unwrap();
    let (_caller, mut own) = call_up(&assistant, &mut actor).await;
    actor.transcript("user", 1, "Undo", false).await;
    actor.transcript("user", 1, "Undo.", true).await;
    actor.delegate("Undo.").await;
    // The assistant is not needed for that.
    assert_eq!(actor.receive().await["type"], "abort_and_restore_queue");
    assert_eq!(hub.stage().surface("s").unwrap().things.len(), 1);
    actor.end().await;

    // While it works, a command does not end the work, except for "stop".
    actor.delegate("Draw a house").await;
    while see(&mut viewport, "mood").await["mood"] != "thinking" {}
    actor.transcript("user", 2, "Show the numbers", true).await;
    actor.delegate("Show the numbers").await;
    assert_eq!(see(&mut viewport, "do").await["what"], "numbers");
    actor.transcript("user", 3, "Stop!", true).await;
    assert_eq!(told(&mut own).await["is"], "quiet");
    assert_eq!(actor.receive().await["type"], "abort_and_restore_queue");
    assert!(actor.call_tool(PAINT, json!({"surface": "s", "edits": [{"kind": "note", "text": "late"}]})).await.1);
    actor.end().await;
    while see(&mut viewport, "mood").await["mood"] != "idle" {}
}

#[tokio::test]
async fn mute_ends_a_live_conversation() {
    let (_hub, assistant, mut actor, mut viewport) = start();
    actor.greet().await;
    let (_page, mut own) = call_up(&assistant, &mut actor).await;
    // It is unmuted already.
    actor.transcript("user", 1, "Unmute.", true).await;
    actor.transcript("user", 2, "Mute.", true).await;
    assert_eq!(told(&mut own).await["is"], "over");
    assert_eq!(actor.receive().await["type"], "live_stop");
    // The setting of the other voice stays as it is.
    while let Ok(message) = viewport.try_recv() {
        assert!(!message.contains(r#""type":"do""#), "{message}");
    }
}

#[tokio::test]
async fn mute_from_elsewhere_ends_a_live_conversation_and_leaves_the_other_voice_as_it_is() {
    let (hub, assistant, mut actor, mut viewport) = start();
    actor.greet().await;
    let (page, mut own) = call_up(&assistant, &mut actor).await;
    let mut mute = || {
        assert!(at_once(&hub, "mute", std::slice::from_ref(&page)));
        let messages = std::iter::from_fn(|| viewport.try_recv().ok());
        let messages = messages.map(|message| serde_json::from_str::<Value>(&message).unwrap());
        messages.filter(|message| message["type"] == "do").map(|message| message["what"].clone()).collect::<Vec<_>>()
    };
    // Every window hears it, because the words can come from one that does not talk.
    assert_eq!(mute(), ["hang-up"]);
    assert_eq!(told(&mut own).await, json!({"type": "do", "what": "hang-up"}));
    assistant.hang_up(page.clone(), None);
    assert_eq!(actor.receive().await["type"], "live_stop");
    // Without one it is about the voice that reads aloud.
    assert_eq!(mute(), ["silent"]);
}

#[tokio::test]
async fn what_the_live_voice_was_saying_ends_with_the_call_in_every_window() {
    for (next, rest) in [(None, vec!["Well, the"]), (Some("Wait"), vec![])] {
        let (_hub, assistant, mut actor, mut viewport) = start();
        actor.greet().await;
        let (page, _own) = call_up(&assistant, &mut actor).await;
        actor.transcript("user", 1, "Tell me", true).await;
        actor.transcript("assistant", 2, "Well, the", false).await;
        assert_eq!(see(&mut viewport, "say").await["done"], false);
        if let Some(words) = next {
            // They have taken its place, so it does not come back.
            actor.transcript("user", 3, words, false).await;
            while see(&mut viewport, "heard").await["text"] != words {}
        }
        assistant.hang_up(page, None);
        assert_eq!(actor.receive().await["type"], "live_stop");
        let messages = std::iter::from_fn(|| viewport.try_recv().ok());
        let messages = messages.map(|message| serde_json::from_str::<Value>(&message).unwrap());
        let ended = messages.filter(|message| message["type"] == "say" && message["done"] == true);
        assert_eq!(ended.map(|message| message["text"].clone()).collect::<Vec<_>>(), rest);
    }
}

#[tokio::test]
async fn what_the_live_voice_was_saying_does_not_come_back_over_something_newer() {
    for voice_goes_on in [false, true] {
        let (_hub, assistant, mut actor, mut viewport) = start();
        actor.greet().await;
        let (page, _own) = call_up(&assistant, &mut actor).await;
        actor.transcript("assistant", 1, "Well, the", false).await;
        see(&mut viewport, "say").await;
        assistant.say(say("Something else"));
        actor.receive().await;
        if voice_goes_on {
            actor.transcript("assistant", 1, "Well, the house", false).await;
            see(&mut viewport, "say").await;
            actor.update(0, json!({"type": "text_delta", "delta": "Here it is."})).await;
            assert_eq!(see(&mut viewport, "say").await["text"], "Here it is.");
        }
        assistant.hang_up(page, None);
        assert_eq!(actor.receive().await["type"], "live_stop");
        let messages: Vec<_> = std::iter::from_fn(|| viewport.try_recv().ok()).collect();
        assert!(!messages.iter().any(|message| message.contains("Well")), "{messages:?}");
    }
}

#[tokio::test]
async fn an_answer_that_outlives_the_live_conversation_is_said_once_and_whole() {
    let ear = Arc::new(Ear::default());
    let silent = r"echo READY; while read -r line; do printf '\000\000\000\000'; done";
    let (_hub, assistant, mut actor, mut viewport) = start_with(|hub| {
        let voice = Voice::start(hub.clone(), ["sh", "-c", silent].map(String::from).into());
        voice.stand_by(&ear);
        Some(Arc::new(voice))
    });
    actor.greet().await;
    let (page, _own) = call_up(&assistant, &mut actor).await;
    actor.delegate("Draw a house").await;
    while see(&mut viewport, "mood").await["mood"] != "thinking" {}
    actor.update(0, json!({"type": "text_delta", "delta": "The house is red. The do"})).await;
    // By the answer to this it has read the words above.
    actor.call_tool(LOOK, json!({})).await;
    assistant.hang_up(page, None);
    assert_eq!(actor.receive().await["type"], "live_stop");
    actor.update(0, json!({"type": "text_delta", "delta": "or is blue."})).await;
    actor.update(0, json!({"type": "text_end", "content": "The house is red. The door is blue."})).await;
    actor.end().await;
    let mut shown = vec![];
    loop {
        let message: Value = serde_json::from_str(&viewport.recv().await.unwrap()).unwrap();
        match message["type"].as_str() {
            Some("say") => shown.push(message["text"].as_str().unwrap().to_owned()),
            Some("mood") if message["mood"] == "idle" => break,
            _ => {}
        }
    }
    assert_eq!(shown, ["The house is red. The door is blue."; 2]);
    let mut said = vec![];
    while said.len() < 2 {
        if let Sound::Begins(sentence) = tokio::time::timeout(Duration::from_secs(5), ear.next()).await.unwrap() {
            said.push(sentence.text);
        }
    }
    assert_eq!(said, ["The house is red.", "The door is blue."]);
    let more = tokio::time::timeout(Duration::from_millis(200), async {
        while !matches!(ear.next().await, Sound::Begins(_)) {}
    });
    assert!(more.await.is_err(), "something was said twice");
}

#[tokio::test]
async fn only_one_viewport_talks_live_at_a_time() {
    let (_hub, assistant, mut actor, _viewport) = start();
    actor.greet().await;
    let (first, mut own) = call_up(&assistant, &mut actor).await;
    let (second, mut other) = Page::new();
    // It hears that before it opens a microphone, and nothing it offers anyway counts.
    assistant.ring(Caller { page: second.clone(), call: 8 });
    assert_eq!(told(&mut other).await["problem"], "You are already talking in another window.");
    assistant.call("another offer".into(), vec![], Caller { page: second.clone(), call: 8 });
    assert_eq!(told(&mut other).await["is"], "over");
    // Hanging up is for who called.
    assistant.hang_up(second.clone(), Some(8));
    assistant.hang_up(first.clone(), Some(7));
    assert_eq!(actor.receive().await["type"], "live_stop");
    // The next call waits until the last one is over. Until the window hangs up, no other can begin.
    ring(&assistant, &second, &mut other, 8).await;
    assistant.ring(Caller { page: first.clone(), call: 8 });
    assert_eq!(told(&mut own).await["is"], "over");
    assistant.call("another offer".into(), vec![], Caller { page: second.clone(), call: 8 });
    actor.transcript("assistant", 9, "a late word", true).await;
    actor.send(json!({"type": "live_end"})).await;
    actor.send(json!({"type": "response", "id": "hang-up", "success": true})).await;
    let command = actor.receive().await;
    assert_eq!(command["sdpOffer"], "another offer");
    // An assistant without a live voice says so, and the way is free again.
    actor.send(json!({"type": "response", "id": command["id"], "success": false, "error": "Unknown command"})).await;
    let over = told(&mut other).await;
    assert_eq!(
        (&over["is"], &over["problem"]),
        (&json!("over"), &json!("The live voice could not be reached: Unknown command"))
    );
    assert_eq!(actor.receive().await["type"], "live_stop");
    actor.send(json!({"type": "response", "id": "hang-up", "success": false, "error": "Unknown command"})).await;
    // Until that window has closed its microphone, no other opens one. What it says about an older call changes nothing.
    assistant.hang_up(second.clone(), Some(7));
    assistant.ring(Caller { page: first.clone(), call: 8 });
    assert_eq!(told(&mut own).await["is"], "over");
    assistant.hang_up(second.clone(), Some(8));
    ring(&assistant, &first, &mut own, 8).await;
    assistant.call("a third".into(), vec![], Caller { page: first, call: 8 });
    assert_eq!(actor.receive().await["sdpOffer"], "a third");
    // When the assistant goes, the conversation goes with it.
    drop(actor);
    assert_eq!(told(&mut own).await, json!({"type": "live", "is": "over", "call": 8, "problem": null}));
}

#[tokio::test]
async fn what_live_words_are_about_is_kept_until_it_is_told() {
    let (hub, assistant, mut actor, mut viewport) = start();
    actor.greet().await;
    hub.edit(serde_json::from_str::<Value>(EDITS).unwrap()["edits"].as_array().unwrap()).unwrap();
    // It was pointed at before the conversation began, and goes along with the call.
    let (page, mut own) = Page::new();
    ring(&assistant, &page, &mut own, 1).await;
    let at_a = vec![Pointed { surface: "s".into(), id: "a".into(), part: None }];
    assistant.call("the offer".into(), at_a.clone(), Caller { page: page.clone(), call: 1 });
    actor.receive().await;
    actor.delegate("Make this red").await;
    // More words, about nothing in particular, do not make the assistant forget it.
    actor.delegate("Actually blue").await;
    // Neither does a look at something that is not there.
    let (problem, failed) = actor.call_tool(LOOK, json!({"surface": "wrong"})).await;
    assert!(failed && problem == "there is no surface `wrong`", "{problem}");
    let blue = || json!({"surface": "s", "edits": [{"op": "set", "id": "a", "color": "sky"}]});
    let (problem, failed) = actor.call_tool(PAINT, blue()).await;
    assert!(failed && problem.contains("The person points at #1 `a` on `s`."), "{problem}");
    assert!(!actor.call_tool(PAINT, blue()).await.1);
    actor.end().await;
    while see(&mut viewport, "mood").await["mood"] != "idle" {}
}

#[tokio::test]
async fn a_viewport_that_calls_again_can_tell_its_calls_apart() {
    let (hub, assistant, mut actor, mut viewport) = start();
    actor.greet().await;
    hub.edit(serde_json::from_str::<Value>(EDITS).unwrap()["edits"].as_array().unwrap()).unwrap();
    let (page, mut own) = call_up(&assistant, &mut actor).await;
    actor.transcript("user", 1, "Hello", false).await;
    assert_eq!(see(&mut viewport, "heard").await["live"], "1-1");
    actor.send(json!({"type": "live_end", "error": "gone"})).await;
    assert_eq!(told(&mut own).await["call"], 7);
    assert_eq!(actor.receive().await["type"], "live_stop");
    ring(&assistant, &page, &mut own, 9).await;
    assistant.call("again".into(), vec![], Caller { page: page.clone(), call: 9 });
    // This call still waits, and already remembers what is pointed at.
    assistant.point(vec![Pointed { surface: "s".into(), id: "a".into(), part: None }], page);
    tokio::time::sleep(Duration::from_millis(50)).await;
    actor.send(json!({"type": "response", "id": "hang-up", "success": true})).await;
    let command = actor.receive().await;
    actor.send(json!({"type": "response", "id": command["id"], "success": true, "data": {"sdpAnswer": "new"}})).await;
    let answer = told(&mut own).await;
    assert_eq!((&answer["is"], &answer["call"]), (&json!("answer"), &json!(9)));
    // Every conversation counts its turns from the start, and still these are other words.
    actor.transcript("user", 1, "Hello again", false).await;
    assert_eq!(see(&mut viewport, "heard").await["live"], "2-1");
    actor.delegate("What is this?").await;
    assert_eq!(told(&mut own).await["is"], "taken");
}

#[tokio::test]
async fn a_spoken_command_never_reaches_the_next_call() {
    let (_hub, assistant, mut actor, mut viewport) = start();
    actor.greet().await;
    let (page, mut own) = call_up(&assistant, &mut actor).await;
    // They are talking, so this opens nothing.
    actor.transcript("user", 1, "Talk to me", true).await;
    actor.transcript("user", 2, "Hang up", true).await;
    // It says which call is over, so that a new one is not meant.
    assert_eq!(told(&mut own).await, json!({"type": "live", "is": "over", "call": 7, "problem": null}));
    assert_eq!(actor.receive().await["type"], "live_stop");
    ring(&assistant, &page, &mut own, 8).await;
    // No window was told to do anything by itself.
    while let Ok(message) = viewport.try_recv() {
        assert!(!message.contains("\"do\""), "{message}");
    }
}

#[tokio::test]
async fn typed_words_are_answered_in_writing_once_the_live_ones_are() {
    let (_hub, assistant, mut actor, mut viewport) = start();
    actor.greet().await;
    let (_page, _own) = call_up(&assistant, &mut actor).await;
    actor.delegate("Draw a house").await;
    actor.update(0, json!({"type": "text_end", "content": "Here is a house."})).await;
    assistant.say(say("And what is the time?"));
    let prompt = actor.receive().await;
    // The live words are answered, and only then the assistant begins with the others.
    actor.send(json!({"type": "agent_end", "messages": [], "isTerminal": false, "yielded": true})).await;
    actor.send(json!({"type": "message_start", "message": {"role": "user"}})).await;
    actor.update(1, json!({"type": "text_end", "content": "It is noon."})).await;
    // What answers the live words is told by the live voice and not shown twice.
    assert_eq!(see(&mut viewport, "say").await["text"], "It is noon.");
    actor.finish(&prompt).await;
    while see(&mut viewport, "mood").await["mood"] != "idle" {}
}

#[tokio::test]
async fn typed_words_right_after_a_live_answer_are_answered_in_writing() {
    for finished in [true, false] {
        let (_hub, assistant, mut actor, mut viewport) = start();
        actor.greet().await;
        let (_page, _own) = call_up(&assistant, &mut actor).await;
        actor.delegate("Draw a house").await;
        assistant.say(say("And what is the time?"));
        let prompt = actor.receive().await;
        actor.update(0, json!({"type": "text_end", "content": "Here is a house."})).await;
        // It goes on without saying that it has answered the live words, or takes the others along before it has.
        let reason = if finished { "stop" } else { "toolUse" };
        actor.send(json!({"type": "turn_end", "message": {"role": "assistant", "stopReason": reason}})).await;
        actor.send(json!({"type": "message_start", "message": {"role": "user"}})).await;
        actor.update(1, json!({"type": "text_end", "content": "It is noon."})).await;
        if finished {
            assert_eq!(see(&mut viewport, "say").await["text"], "It is noon.");
        }
        actor.end().await;
        actor.finish(&prompt).await;
        loop {
            let message: Value = serde_json::from_str(&viewport.recv().await.unwrap()).unwrap();
            assert_ne!(message["type"], "say", "the live voice tells it");
            if message["mood"] == "idle" {
                break;
            }
        }
    }
}

#[tokio::test]
async fn a_viewport_that_missed_something_starts_afresh() {
    let (page, mut own) = Page::new();
    (0..100).for_each(|_| page.tell(&json!({})));
    assert!(tokio::time::timeout(Duration::from_millis(20), page.behind()).await.is_err());
    page.tell(&json!({"type": "live", "is": "over"}));
    tokio::time::timeout(Duration::from_secs(5), page.behind()).await.expect("nobody noticed");
    assert!(own.recv().await.is_some());
}

#[tokio::test]
async fn calls_are_told_apart_across_two_assistants() {
    let hub = Arc::new(Hub::open(None).unwrap());
    let (connections, mut actors): (Vec<_>, Vec<_>) = [connection(), connection()].into_iter().unzip();
    let connections = Mutex::new(connections);
    let connect = move || connections.lock().unwrap().pop().ok_or_else(|| anyhow::anyhow!("it is gone"));
    let assistant = Assistant::with(hub.clone(), None, connect);
    let mut viewport = hub.watch().1;
    for nth in 1..=2 {
        let mut actor = actors.pop().unwrap();
        actor.greet().await;
        if nth == 2 {
            assert_eq!(actor.receive().await["type"], "prompt");
            assert_eq!(see(&mut viewport, "heard").await["text"], "Are you there?");
        }
        let (page, _own) = call_up(&assistant, &mut actor).await;
        actor.transcript("user", 1, "Hello", false).await;
        assert_eq!(see(&mut viewport, "heard").await["live"], format!("{nth}-1"));
        drop(actor);
        assistant.hang_up(page, None);
        if nth == 1 {
            // Words wake the next one.
            while see(&mut viewport, "mood").await["mood"] != "away" {}
            assistant.say(say("Are you there?"));
        }
    }
}

#[test]
fn only_the_window_where_it_was_said_opens_or_closes_its_microphone() {
    let hub = Hub::open(None).unwrap();
    let mut viewports = hub.watch().1;
    let (page, mut own) = Page::new();
    let mut broadcast = || serde_json::from_str::<Value>(&viewports.try_recv().unwrap()).unwrap();
    for (words, what) in [("Talk to me.", "call"), ("Hang up.", "hang-up")] {
        assert!(at_once(&hub, words, slice::from_ref(&page)));
        assert_eq!(broadcast()["type"], "heard");
        // Always on this way and never on the other, or the one said last could arrive first.
        assert_eq!(serde_json::from_str::<Value>(&own.try_recv().unwrap()).unwrap()["what"], what);
    }
    assert!(at_once(&hub, "hang up", &[]));
    assert_eq!(broadcast()["type"], "heard");
    assert!(is_call("talk to me") && at_once(&hub, "talk to me", &[]));
    assert_eq!((broadcast()["type"].take(), broadcast()["type"].take()), (json!("heard"), json!("problem")));
}

/// A canvas that may prepare early, one of its viewports, and an assistant that is ready.
struct Prepared {
    hub: Arc<Hub>,
    assistant: Assistant,
    actor: Actor,
    viewport: Receiver<Arc<str>>,
    /// The viewport that dictates: the way back to it, and its ear.
    page: Page,
    ear: Arc<Ear>,
}

/// `patience` is how long an early turn waits for its final words. The assistant begins on reported words at once.
async fn prepare(mode: early::Eager, patience: Duration) -> Prepared {
    prepare_with(mode, patience, Duration::ZERO, |_, _| None).await
}

/// `settle` is how long reported words have to stand before the assistant begins on them.
async fn prepare_with(
    mode: early::Eager,
    patience: Duration,
    settle: Duration,
    voice: impl FnOnce(&Arc<Hub>, &Arc<Ear>) -> Option<Arc<Voice>>,
) -> Prepared {
    let hub = Arc::new(Hub::open(None).unwrap());
    let (neopi, mut actor) = connection();
    let connection = Mutex::new(Some(neopi));
    let mut viewport = hub.watch().1;
    let connect = move || connection.lock().unwrap().take().ok_or_else(|| anyhow::anyhow!("it is gone"));
    let ear = Arc::new(Ear::default());
    let (asks, heard) = mpsc::unbounded_channel();
    let mut conversation = Conversation::new(hub.clone(), voice(&hub, &ear), Arc::new(Early::new(mode)), connect);
    (conversation.gate.patience, conversation.gate.settle) = (patience, settle);
    tokio::spawn(conversation.run(heard));
    let assistant = Assistant { hub: hub.clone(), asks };
    actor.greet().await;
    while see(&mut viewport, "mood").await["mood"] != "idle" {}
    Prepared { hub, assistant, actor, viewport, page: Page::new().0, ear }
}

/// A voice that says every sentence without a sound, heard by this ear.
fn silent_voice(hub: &Arc<Hub>, ear: &Arc<Ear>) -> Option<Arc<Voice>> {
    let silent = r"echo READY; while read -r line; do printf '\000\000\000\000'; done";
    let voice = Voice::start(hub.clone(), ["sh", "-c", silent].map(String::from).into());
    voice.stand_by(ear);
    Some(Arc::new(voice))
}

impl Prepared {
    /// The viewport reports that these words wait to be sent, and what the person points at.
    fn arm_at(&self, revision: u64, text: &str, pointed: &[Pointed]) {
        let armed = json!({"is": "armed", "request": 1, "revision": revision, "text": text, "pointed": pointed, "view": self.hub.view()});
        self.assistant.early(serde_json::from_value(armed).unwrap(), self.page.clone(), self.ear.clone());
    }

    fn arm(&self, revision: u64, text: &str) {
        self.arm_at(revision, text, &[]);
    }

    /// Something stopped the fuse of these words.
    fn withdraw(&self, revision: u64) {
        let withdrawn = json!({"is": "withdrawn", "request": 1, "revision": revision, "by": "edit"});
        self.assistant.early(serde_json::from_value(withdrawn).unwrap(), self.page.clone(), self.ear.clone());
    }

    /// The viewport sends the words it reported.
    fn send_at(&self, revision: u64, text: &str, pointed: &[Pointed]) {
        let early = Some(early::Stamp { request: 1, revision });
        let utterance = Utterance { text: text.into(), pointed: pointed.to_vec(), view: Some(self.hub.view()), early };
        self.assistant.say_from(utterance, Some(self.ear.clone()));
    }

    fn send(&self, revision: u64, text: &str) {
        self.send_at(revision, text, &[]);
    }

    /// The kinds of everything the viewports were sent since this was last asked.
    fn seen(&mut self) -> Vec<String> {
        let mut kinds = vec![];
        while let Ok(message) = self.viewport.try_recv() {
            kinds.push(serde_json::from_str::<Value>(&message).unwrap()["type"].as_str().unwrap().to_owned());
        }
        kinds
    }

    /// The assistant hears that an early turn is dropped: these calls of it are refused, and then it is told to stop.
    /// It says that it did, and how the turn ended.
    async fn dropped(&mut self, early: &Value, calls: &[&str]) {
        for call in calls {
            let refusal = self.actor.receive().await;
            assert_eq!((&refusal["id"], &refusal["isError"]), (&json!(call), &json!(true)), "{refusal}");
        }
        let stop = self.actor.receive().await;
        assert_eq!(stop["type"], "abort_and_restore_queue", "{stop}");
        self.actor.send(json!({"type": "response", "id": stop["id"], "success": true, "data": {}})).await;
        self.actor.send(json!({"type": "prompt_result", "id": early["id"], "status": "aborted"})).await;
    }

    /// These words reach the assistant the ordinary way, and nothing that was prepared before came to be seen. It
    /// answers them in a few words, and then nothing else arrives: they were delivered once. Returns the message.
    async fn delivered_once(&mut self, text: &str) -> String {
        let prompt = self.actor.receive().await;
        let message = prompt["message"].as_str().unwrap_or_default().to_owned();
        assert!(prompt["type"] == "prompt" && message.ends_with(&format!("The person says: {text}")), "{prompt}");
        let seen = self.seen();
        assert!(!seen.iter().any(|kind| kind == "say"), "{seen:?}");
        self.actor.send(heard()).await;
        self.actor.update(9, json!({"type": "text_end", "content": "Gladly."})).await;
        assert_eq!(see(&mut self.viewport, "say").await["text"], "Gladly.");
        self.actor.finish(&prompt).await;
        while see(&mut self.viewport, "mood").await["mood"] != "idle" {}
        self.actor.hears_nothing().await;
        message
    }
}

impl Actor {
    /// Reads the canvas. For an early turn that holds no call yet this is answered at once, and in the order things
    /// were sent. So everything sent before it has been taken by now, and nothing else was answered.
    async fn look(&mut self) -> String {
        self.send(json!({"type": "host_tool_call", "id": "look", "toolName": LOOK, "arguments": {}})).await;
        let answer = self.receive().await;
        assert_eq!((&answer["type"], &answer["id"]), (&json!("host_tool_result"), &json!("look")), "{answer}");
        answer["result"]["content"][0]["text"].as_str().unwrap().into()
    }

    /// The canvas has nothing more to say to the assistant.
    async fn hears_nothing(&mut self) {
        let more = tokio::time::timeout(Duration::from_millis(100), self.input.next_line()).await;
        assert!(more.is_err(), "{more:?}");
    }

    /// The result of a call: its id, whether it was refused, and what it says.
    async fn result(&mut self) -> (String, bool, String) {
        let answer = self.receive().await;
        assert_eq!(answer["type"], "host_tool_result", "{answer}");
        let text = |value: &Value| value.as_str().unwrap().to_owned();
        (text(&answer["id"]), answer["isError"] == true, text(&answer["result"]["content"][0]["text"]))
    }
}

/// Lets the conversation take everything that was sent to it so far. No clock is involved: the test and the conversation
/// take turns on one thread, and the conversation only gives its turn back when there is nothing left for it to do.
async fn settle() {
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
}

fn heard() -> Value {
    json!({"type": "message_start", "message": {"role": "user"}})
}

/// A complete paint call with these arguments.
fn paint(id: &str, arguments: &str) -> Value {
    let arguments: Value = serde_json::from_str(arguments).unwrap();
    json!({"type": "host_tool_call", "id": id, "toolCallId": id, "toolName": PAINT, "arguments": arguments})
}

const READY: early::Eager = early::Eager::Ready;
const RED: &str = r#"{"surface":"s","edits":[{"op":"set","id":"a","color":"rose"}]}"#;

#[tokio::test]
async fn nothing_of_an_early_turn_is_answered_drafted_shown_or_said_before_the_final_words() {
    let mut canvas = prepare(READY, early::PATIENCE).await;
    canvas.arm(1, "Put hello on a board");
    let early = canvas.actor.receive().await;
    assert_eq!(early["message"], "[canvas]\nThe canvas is empty.\n[/canvas]\nThe person says: Put hello on a board");
    canvas.actor.send(heard()).await;
    canvas.actor.update(0, json!({"type": "text_delta", "delta": "Here "})).await;
    canvas.actor.update(0, json!({"type": "text_delta", "delta": "it is."})).await;
    canvas.actor.update(0, json!({"type": "text_end", "content": "Here it is."})).await;
    canvas.actor.update(1, json!({"type": "toolcall_start", "block": {"id": "one", "name": PAINT}})).await;
    canvas.actor.update(1, json!({"type": "toolcall_delta", "delta": &EDITS[..30]})).await;
    canvas.actor.update(1, json!({"type": "toolcall_delta", "delta": &EDITS[30..]})).await;
    canvas.actor.send(paint("one", EDITS)).await;
    settle().await;
    // Not even the line at the bottom has moved.
    assert_eq!(canvas.seen(), Vec::<String>::new());
    assert!(canvas.hub.picture().surfaces.is_empty());

    canvas.send(1, "Put hello on a board");
    // Now all of it, in the order it was written.
    assert_eq!(see(&mut canvas.viewport, "heard").await["text"], "Put hello on a board");
    assert_eq!(see(&mut canvas.viewport, "mood").await["mood"], "thinking");
    let said = see(&mut canvas.viewport, "say").await;
    assert_eq!((&said["text"], &said["done"]), (&json!("Here it is."), &json!(false)));
    assert_eq!(see(&mut canvas.viewport, "say").await["done"], true);
    assert_eq!(see(&mut canvas.viewport, "stage").await["shown"][0]["scene"]["nodes"][0]["thing"], "a");
    assert_eq!(canvas.actor.result().await, ("one".into(), false, "Done. New: #1 a.".into()));
    assert_eq!(canvas.hub.stage().current().unwrap().things.len(), 1);
    canvas.actor.finish(&early).await;
    while see(&mut canvas.viewport, "mood").await["mood"] != "idle" {}
    // The final words were answered by what was prepared, so they are not sent as well.
    canvas.actor.hears_nothing().await;
}

#[tokio::test]
async fn two_calls_of_an_early_turn_are_both_held_and_each_is_one_step() {
    let mut canvas = prepare(READY, early::PATIENCE).await;
    canvas.arm(1, "Put hello on a board");
    let early = canvas.actor.receive().await;
    let more = r#"{"surface":"s","edits":[{"kind":"note","id":"b","text":"More"}]}"#;
    canvas.actor.send(paint("one", EDITS)).await;
    canvas.actor.send(paint("two", more)).await;
    settle().await;
    assert!(canvas.seen().is_empty() && canvas.hub.picture().surfaces.is_empty());

    canvas.send(1, "Put hello on a board");
    assert_eq!(canvas.actor.result().await, ("one".into(), false, "Done. New: #1 a.".into()));
    let (call, refused, _) = canvas.actor.result().await;
    assert_eq!((call.as_str(), refused), ("two", false));
    canvas.actor.finish(&early).await;
    canvas.actor.hears_nothing().await;
    // One step back for each call, as after any other answer.
    let things = || canvas.hub.stage().current().map(|surface| surface.things.len());
    assert_eq!(things(), Some(2));
    assert!(canvas.hub.step(true));
    assert_eq!(things(), Some(1));
    assert!(canvas.hub.step(true) && things().is_none() && !canvas.hub.step(true));
}

#[tokio::test]
async fn final_words_that_come_before_the_first_call_are_answered_by_the_early_turn() {
    let mut canvas = prepare(READY, early::PATIENCE).await;
    canvas.arm(1, "Put hello on a board");
    let early = canvas.actor.receive().await;
    canvas.send(1, " Put hello on a board ");
    assert_eq!(see(&mut canvas.viewport, "mood").await["mood"], "thinking");
    // From here on it is an answer like any other.
    canvas.actor.send(heard()).await;
    canvas.actor.update(0, json!({"type": "text_delta", "delta": "Here"})).await;
    assert_eq!(see(&mut canvas.viewport, "say").await["text"], "Here");
    canvas.actor.update(1, json!({"type": "toolcall_start", "block": {"id": "one", "name": PAINT}})).await;
    canvas.actor.update(1, json!({"type": "toolcall_delta", "delta": &EDITS[..EDITS.len() - 2]})).await;
    assert_eq!(see(&mut canvas.viewport, "stage").await["shown"][0]["scene"]["nodes"][0]["thing"], "a");
    canvas.actor.send(paint("one", EDITS)).await;
    assert_eq!(canvas.actor.result().await, ("one".into(), false, "Done. New: #1 a.".into()));
    canvas.actor.finish(&early).await;
    while see(&mut canvas.viewport, "mood").await["mood"] != "idle" {}
    canvas.actor.hears_nothing().await;
}

#[tokio::test]
async fn an_early_turn_reads_the_canvas_at_once_until_it_holds_a_call() {
    let mut canvas = prepare(READY, early::PATIENCE).await;
    canvas.hub.edit(serde_json::from_str::<Value>(EDITS).unwrap()["edits"].as_array().unwrap()).unwrap();
    canvas.seen();
    canvas.arm(1, "Make it red");
    let early = canvas.actor.receive().await;
    assert!(canvas.actor.look().await.contains("Hello"));
    let missing = json!({"type": "host_tool_call", "id": "x", "toolName": LOOK, "arguments": {"surface": "x"}});
    canvas.actor.send(missing).await;
    assert_eq!(canvas.actor.result().await, ("x".into(), true, "there is no surface `x`".into()));
    // After a call that is held, it would read what that call has not changed yet. So it waits with it.
    canvas.actor.send(paint("one", RED)).await;
    canvas.actor.send(json!({"type": "host_tool_call", "id": "after", "toolName": LOOK, "arguments": {}})).await;
    settle().await;
    canvas.actor.hears_nothing().await;
    assert!(canvas.seen().is_empty());
    canvas.send(1, "Make it red");
    // What it read before is not answered again.
    assert_eq!(canvas.actor.result().await.0, "one");
    let (call, refused, text) = canvas.actor.result().await;
    assert!(call == "after" && !refused && text.contains("rose"), "{text}");
    canvas.actor.finish(&early).await;
    canvas.actor.hears_nothing().await;
}

#[tokio::test]
async fn an_early_answer_of_words_alone_is_shown_and_said_only_after_the_final_words() {
    let mut canvas = prepare_with(READY, early::PATIENCE, Duration::ZERO, silent_voice).await;
    canvas.arm(1, "How are you");
    let early = canvas.actor.receive().await;
    canvas.actor.send(heard()).await;
    canvas.actor.update(0, json!({"type": "text_delta", "delta": "Very well. And"})).await;
    canvas.actor.update(0, json!({"type": "text_end", "content": "Very well. And you?"})).await;
    // It is done before the person is.
    canvas.actor.finish(&early).await;
    canvas.actor.look().await;
    assert!(canvas.seen().is_empty());
    assert!(tokio::time::timeout(Duration::from_millis(100), canvas.ear.next()).await.is_err());

    canvas.send(1, "How are you");
    // The voice falls silent for the words as for any others, and then says the answer.
    assert!(hear(&canvas.ear).await.is_empty());
    assert_eq!(canvas.ear.next().await, Sound::Answer { goes_on: false });
    let said = see(&mut canvas.viewport, "say").await;
    assert_eq!((&said["text"], &said["aloud"]), (&json!("Very well. And"), &json!(true)));
    loop {
        match tokio::time::timeout(Duration::from_secs(10), canvas.ear.next()).await.expect("nothing was heard") {
            Sound::Begins(sentence) => {
                assert_eq!(sentence.text, "Very well.");
                break;
            }
            other => assert_ne!(other, Sound::Hush),
        }
    }
    while see(&mut canvas.viewport, "mood").await["mood"] != "idle" {}
    canvas.actor.hears_nothing().await;
}

#[tokio::test]
async fn an_early_answer_that_is_complete_is_dropped_without_a_stop() {
    let mut canvas = prepare(READY, early::PATIENCE).await;
    canvas.arm(1, "How are you");
    let early = canvas.actor.receive().await;
    canvas.actor.send(heard()).await;
    canvas.actor.update(0, json!({"type": "text_end", "content": "Very well."})).await;
    canvas.actor.finish(&early).await;
    canvas.actor.look().await;
    canvas.send(1, "How are you today");
    // There is nothing left to stop, so the next thing the assistant hears are the final words.
    canvas.delivered_once("How are you today").await;
    assert!(canvas.hub.said().iter().all(|said| !said.contains("Very well.")));
}

#[tokio::test]
async fn other_final_words_drop_what_was_prepared_and_are_answered_alone() {
    let mut canvas = prepare(READY, early::PATIENCE).await;
    canvas.arm(1, "Draw a pie chart");
    let early = canvas.actor.receive().await;
    canvas.actor.send(heard()).await;
    canvas.actor.update(0, json!({"type": "text_end", "content": "A pie chart."})).await;
    canvas.actor.send(paint("one", EDITS)).await;
    settle().await;
    canvas.send(1, "Draw a pie chart. No, a bar chart.");
    canvas.dropped(&early, &["one"]).await;
    // The assistant is told about the canvas once more, because what it was told early is withdrawn with those words.
    let message = canvas.delivered_once("Draw a pie chart. No, a bar chart.").await;
    assert!(message.starts_with("[canvas]\nThe canvas is empty.\n[/canvas]\n"), "{message}");
    assert!(canvas.hub.stage().surfaces.is_empty());
}

#[tokio::test]
async fn pointing_at_something_else_drops_what_was_prepared() {
    let mut canvas = prepare(READY, early::PATIENCE).await;
    canvas.hub.edit(serde_json::from_str::<Value>(EDITS).unwrap()["edits"].as_array().unwrap()).unwrap();
    canvas.arm(1, "Make this red");
    let early = canvas.actor.receive().await;
    canvas.actor.send(paint("one", RED)).await;
    settle().await;
    let at_a = [Pointed { surface: "s".into(), id: "a".into(), part: None }];
    canvas.send_at(1, "Make this red", &at_a);
    canvas.dropped(&early, &["one"]).await;
    let message = canvas.delivered_once("Make this red").await;
    assert!(message.contains("The person points at #1 `a` on `s`."), "{message}");
    assert!(!canvas.hub.stage().current().unwrap().things[0].props.contains_key("color"));
}

#[tokio::test]
async fn turning_to_another_surface_drops_what_was_prepared() {
    let mut canvas = prepare(READY, early::PATIENCE).await;
    for surface in ["b", "a"] {
        let open = json!({"op": "open", "surface": surface, "module": "board"});
        canvas.hub.edit(&[open, json!({"kind": "note", "id": "n", "text": surface})]).unwrap();
    }
    canvas.arm(1, "Remove number one");
    let early = canvas.actor.receive().await;
    assert!(early["message"].as_str().unwrap().contains("The person sees `a`."), "{early}");
    canvas.actor.send(paint("one", r##"{"surface":"a","edits":[{"op":"remove","id":"#1"}]}"##)).await;
    settle().await;
    canvas.hub.show(&["b".into()]).unwrap();
    canvas.send(1, "Remove number one");
    canvas.dropped(&early, &["one"]).await;
    let message = canvas.delivered_once("Remove number one").await;
    assert!(message.contains("The person sees `b`."), "{message}");
    let left = |surface: &str| canvas.hub.stage().surface(surface).unwrap().things.len();
    assert_eq!((left("a"), left("b")), (1, 1));
}

#[tokio::test]
async fn a_drag_in_between_drops_what_was_prepared() {
    let mut canvas = prepare(READY, early::PATIENCE).await;
    canvas.hub.edit(serde_json::from_str::<Value>(EDITS).unwrap()["edits"].as_array().unwrap()).unwrap();
    canvas.arm(1, "Make it red");
    let early = canvas.actor.receive().await;
    canvas.actor.send(paint("one", RED)).await;
    settle().await;
    canvas.hub.gesture(&crate::hub::Hand::default(), "s", "a", modules::Gesture::Move([300.0, 0.0]), false).unwrap();
    canvas.send(1, "Make it red");
    canvas.dropped(&early, &["one"]).await;
    // The assistant learns where the note is now, together with the words.
    let message = canvas.delivered_once("Make it red").await;
    assert!(message.contains("300"), "{message}");
    let note = canvas.hub.stage().current().unwrap().things[0].clone();
    assert_eq!((note.pos, note.props.contains_key("color")), (Some([300.0, 0.0]), false));
}

#[tokio::test]
async fn a_call_that_the_assistant_takes_back_is_never_carried_out() {
    let mut canvas = prepare(READY, early::PATIENCE).await;
    canvas.arm(1, "Put hello on a board");
    let early = canvas.actor.receive().await;
    canvas.actor.send(paint("one", EDITS)).await;
    canvas.actor.send(json!({"type": "host_tool_cancel", "id": "x", "targetId": "one"})).await;
    canvas.actor.look().await;
    canvas.send(1, "Put hello on a board");
    // It does not wait for an answer any more, and gets none.
    canvas.dropped(&early, &[]).await;
    canvas.delivered_once("Put hello on a board").await;
    assert!(canvas.hub.stage().surfaces.is_empty());
}

#[tokio::test]
async fn an_early_turn_does_not_wait_for_ever_for_its_final_words() {
    let mut canvas = prepare(READY, Duration::from_millis(500)).await;
    canvas.arm(1, "Put hello on a board");
    let early = canvas.actor.receive().await;
    canvas.actor.send(paint("one", EDITS)).await;
    canvas.dropped(&early, &["one"]).await;
    assert!(canvas.seen().is_empty() && canvas.hub.stage().surfaces.is_empty());
    // They can still come, and then they are words like any others.
    canvas.send(1, "Put hello on a board");
    canvas.delivered_once("Put hello on a board").await;
}

#[tokio::test]
async fn words_whose_fuse_was_stopped_are_dropped_and_the_next_ones_prepared() {
    let mut canvas = prepare(READY, early::PATIENCE).await;
    canvas.arm(1, "Put hello");
    let first = canvas.actor.receive().await;
    canvas.actor.send(paint("one", EDITS)).await;
    // Another revision is not what is held.
    canvas.withdraw(7);
    settle().await;
    canvas.actor.hears_nothing().await;
    canvas.withdraw(1);
    assert_eq!(canvas.actor.result().await.0, "one");
    let stop = canvas.actor.receive().await;
    assert_eq!(stop["type"], "abort_and_restore_queue");
    // The person goes on talking, and the assistant begins anew before it has said that it stopped.
    canvas.arm(2, "Put hello on a board");
    let second = canvas.actor.receive().await;
    assert_eq!(second["message"], "[canvas]\nThe canvas is empty.\n[/canvas]\nThe person says: Put hello on a board");
    // What still comes from the first turn is too late.
    canvas.actor.send(paint("late", EDITS)).await;
    let (call, refused, _) = canvas.actor.result().await;
    assert_eq!((call.as_str(), refused), ("late", true));
    canvas.actor.send(json!({"type": "response", "id": stop["id"], "success": true, "data": {}})).await;
    canvas.actor.send(json!({"type": "prompt_result", "id": first["id"], "status": "aborted"})).await;
    canvas.actor.send(heard()).await;
    canvas.actor.send(paint("two", EDITS)).await;
    settle().await;
    assert!(canvas.seen().is_empty() && canvas.hub.stage().surfaces.is_empty());
    canvas.send(2, "Put hello on a board");
    assert_eq!(canvas.actor.result().await, ("two".into(), false, "Done. New: #1 a.".into()));
    canvas.actor.finish(&second).await;
    while see(&mut canvas.viewport, "mood").await["mood"] != "idle" {}
    canvas.actor.hears_nothing().await;
}

#[tokio::test]
async fn words_have_to_stand_for_a_moment_before_the_assistant_begins_on_them() {
    let (settle, longer) = (Duration::from_millis(100), Duration::from_millis(300));
    let mut canvas = prepare_with(READY, early::PATIENCE, settle, |_, _| None).await;
    // A program types word by word: the end of every word lights the fuse, and the next letter stops it.
    for (revision, words) in [(1, "Put"), (2, "Put hello"), (3, "Put hello on")] {
        canvas.arm(revision, words);
        canvas.withdraw(revision);
    }
    tokio::time::sleep(longer).await;
    canvas.actor.hears_nothing().await;
    // Words that are sent before they have stood long enough are words like any others, and are not begun on as well.
    canvas.arm(4, "Put hello on a board");
    canvas.send(4, "Put hello on a board");
    let prompt = canvas.actor.receive().await;
    tokio::time::sleep(longer).await;
    canvas.actor.hears_nothing().await;
    canvas.actor.finish(&prompt).await;
    while see(&mut canvas.viewport, "mood").await["mood"] != "idle" {}
    // A pause: now it begins, and nothing shows it.
    canvas.arm(5, "And a note beside it");
    let early = canvas.actor.receive().await;
    assert!(early["message"].as_str().unwrap().ends_with("The person says: And a note beside it"), "{early}");
    assert!(canvas.seen().is_empty());
}

#[tokio::test]
async fn an_early_turn_that_fails_says_nothing_and_the_final_words_come_back_whole() {
    let mut canvas = prepare(READY, early::PATIENCE).await;
    canvas.arm(1, "Put hello on a board");
    let early = canvas.actor.receive().await;
    let failure = |prompt: &Value| json!({"type": "prompt_result", "id": prompt["id"], "status": "error", "error": {"message": "No credit"}});
    canvas.actor.send(paint("one", EDITS)).await;
    canvas.actor.send(failure(&early)).await;
    // The call it left behind is refused, and that is all. The person has not asked for anything yet, so there is
    // nothing to tell them and nothing to give back.
    let (call, refused, _) = canvas.actor.result().await;
    assert_eq!((call.as_str(), refused), ("one", true));
    assert!(canvas.seen().is_empty());
    canvas.send(1, "Put hello on a board");
    let prompt = canvas.actor.receive().await;
    assert!(prompt["message"].as_str().unwrap().ends_with("The person says: Put hello on a board"), "{prompt}");
    canvas.actor.send(failure(&prompt)).await;
    assert_eq!(see(&mut canvas.viewport, "problem").await["text"], "No credit");
    assert_eq!(see(&mut canvas.viewport, "unsaid").await["text"], "Put hello on a board");
    canvas.actor.hears_nothing().await;
    assert!(!canvas.seen().iter().any(|kind| kind == "unsaid") && canvas.hub.stage().surfaces.is_empty());
}

#[tokio::test]
async fn an_early_turn_that_fails_while_the_one_before_is_still_being_stopped_says_nothing() {
    let mut canvas = prepare(READY, early::PATIENCE).await;
    canvas.arm(1, "Put hello");
    let first = canvas.actor.receive().await;
    canvas.withdraw(1);
    let stop = canvas.actor.receive().await;
    assert_eq!(stop["type"], "abort_and_restore_queue");
    canvas.arm(2, "Put hello on a board");
    let second = canvas.actor.receive().await;
    // The assistant has not said yet that it stopped, and the next turn already ends badly.
    let failure = json!({"type": "prompt_result", "id": second["id"], "status": "error", "error": {"message": "No"}});
    canvas.actor.send(failure).await;
    settle().await;
    assert!(canvas.seen().is_empty());
    canvas.actor.send(json!({"type": "response", "id": stop["id"], "success": true, "data": {}})).await;
    canvas.actor.send(json!({"type": "prompt_result", "id": first["id"], "status": "aborted"})).await;
    canvas.send(2, "Put hello on a board");
    canvas.delivered_once("Put hello on a board").await;
}

#[tokio::test]
async fn confirmed_words_come_back_if_the_assistant_is_lost_before_it_heard_them() {
    let mut canvas = prepare(READY, early::PATIENCE).await;
    let at_a = [Pointed { surface: "s".into(), id: "a".into(), part: None }];
    canvas.arm_at(1, "Make this red", &at_a);
    canvas.actor.receive().await;
    canvas.send_at(1, "Make this red", &at_a);
    while see(&mut canvas.viewport, "mood").await["mood"] != "thinking" {}
    drop(canvas.actor);
    // Once, and with what they were about.
    let back = see(&mut canvas.viewport, "unsaid").await;
    assert_eq!((&back["text"], &back["pointed"][0]["id"]), (&json!("Make this red"), &json!("a")));
    tokio::time::sleep(Duration::from_millis(50)).await;
    while let Ok(message) = canvas.viewport.try_recv() {
        assert!(!message.contains("unsaid"), "{message}");
    }
}

#[tokio::test]
async fn stopping_drops_an_early_turn_and_stops_a_confirmed_one_as_any_other() {
    let mut canvas = prepare(READY, early::PATIENCE).await;
    canvas.arm(1, "Put hello on a board");
    let early = canvas.actor.receive().await;
    canvas.actor.send(paint("one", EDITS)).await;
    settle().await;
    // Escape, while nothing is to be seen of it.
    canvas.assistant.stop(Some(canvas.ear.clone()));
    assert_eq!(canvas.actor.result().await.2, "The person said stop. Nothing was changed.");
    canvas.dropped(&early, &[]).await;
    assert!(canvas.seen().is_empty() && canvas.hub.stage().surfaces.is_empty());

    canvas.arm(2, "Put hello on a board");
    let early = canvas.actor.receive().await;
    canvas.actor.update(0, json!({"type": "toolcall_start", "block": {"name": PAINT}})).await;
    canvas.actor.update(0, json!({"type": "toolcall_delta", "delta": &EDITS[..EDITS.len() - 2]})).await;
    canvas.actor.look().await;
    assert!(canvas.seen().is_empty());
    canvas.send(2, "Put hello on a board");
    assert_eq!(see(&mut canvas.viewport, "stage").await["shown"].as_array().unwrap().len(), 1);
    // "Stop", once: it ends the answer and takes back the draft, as it does for words that were not prepared.
    canvas.assistant.say(say("Stop!"));
    assert_eq!(canvas.actor.receive().await["type"], "abort_and_restore_queue");
    assert!(see(&mut canvas.viewport, "stage").await["shown"].as_array().unwrap().is_empty());
    canvas.actor.send(paint("late", EDITS)).await;
    assert_eq!(canvas.actor.result().await, ("late".into(), true, "The person said stop. Nothing was changed.".into()));
    assert!(canvas.hub.stage().surfaces.is_empty());
    canvas.actor.finish(&early).await;
    while see(&mut canvas.viewport, "mood").await["mood"] != "idle" {}
    canvas.actor.hears_nothing().await;
}

#[tokio::test]
async fn words_from_elsewhere_drop_what_was_prepared_and_both_are_delivered_once() {
    let mut canvas = prepare(READY, early::PATIENCE).await;
    canvas.arm(1, "Put hello on a board");
    let early = canvas.actor.receive().await;
    canvas.actor.send(paint("one", EDITS)).await;
    settle().await;
    // Another window, or a program.
    canvas.assistant.say(say("What time is it"));
    canvas.dropped(&early, &["one"]).await;
    canvas.delivered_once("What time is it").await;
    canvas.send(1, "Put hello on a board");
    canvas.delivered_once("Put hello on a board").await;
    assert!(canvas.hub.stage().surfaces.is_empty());
}

#[tokio::test]
async fn an_early_turn_goes_with_its_viewport_and_with_a_live_conversation() {
    let mut canvas = prepare(READY, early::PATIENCE).await;
    canvas.arm(1, "Put hello on a board");
    let early = canvas.actor.receive().await;
    canvas.actor.send(paint("one", EDITS)).await;
    // Another viewport that goes away takes nothing with it.
    canvas.assistant.hang_up(Page::new().0, None);
    settle().await;
    canvas.actor.hears_nothing().await;
    canvas.assistant.hang_up(canvas.page.clone(), None);
    canvas.dropped(&early, &["one"]).await;

    canvas.arm(2, "Put hello on a board");
    let early = canvas.actor.receive().await;
    canvas.actor.send(paint("two", EDITS)).await;
    let (page, mut own) = Page::new();
    ring(&canvas.assistant, &page, &mut own, 7).await;
    canvas.assistant.call("the offer".into(), vec![], Caller { page, call: 7 });
    canvas.dropped(&early, &["two"]).await;
    assert_eq!(canvas.actor.receive().await["type"], "live_connect");
    // While a microphone is open, nothing is prepared.
    canvas.arm(3, "Put hello on a board");
    canvas.actor.hears_nothing().await;
    assert!(canvas.seen().is_empty() && canvas.hub.stage().surfaces.is_empty());
}

#[tokio::test]
async fn words_from_a_live_conversation_drop_what_was_prepared() {
    let mut canvas = prepare(READY, early::PATIENCE).await;
    canvas.arm(1, "Put hello on a board");
    let early = canvas.actor.receive().await;
    canvas.actor.send(paint("one", EDITS)).await;
    // They can still come when the call is over, and then they are in the same answer as the early words.
    canvas.actor.delegate("Put hello on a board").await;
    canvas.dropped(&early, &["one"]).await;
    assert!(canvas.hub.stage().surfaces.is_empty());
}

#[tokio::test]
async fn nothing_is_prepared_while_the_assistant_is_busy_or_for_words_that_need_none() {
    let mut canvas = prepare(READY, early::PATIENCE).await;
    canvas.arm(1, "Undo that.");
    canvas.arm(2, "  ");
    canvas.actor.hears_nothing().await;
    canvas.assistant.say(say("hello"));
    let prompt = canvas.actor.receive().await;
    canvas.arm(3, "and more");
    canvas.actor.hears_nothing().await;
    // Their final words are words like any others.
    canvas.send(3, "and more");
    assert!(canvas.actor.receive().await["message"].as_str().unwrap().ends_with("The person says: and more"));
    canvas.actor.finish(&prompt).await;
}

#[tokio::test]
async fn without_the_switch_a_report_about_unsent_words_starts_nothing() {
    for mode in [early::Eager::Off, early::Eager::Measure] {
        let mut canvas = prepare(mode, early::PATIENCE).await;
        canvas.arm(1, "Put hello on a board");
        canvas.actor.hears_nothing().await;
        canvas.send(1, "Put hello on a board");
        let prompt = canvas.actor.receive().await;
        assert_eq!(
            prompt["message"],
            "[canvas]\nThe canvas is empty.\n[/canvas]\nThe person says: Put hello on a board"
        );
        // A call that is taken back was answered long ago, as ever.
        canvas.actor.send(paint("one", EDITS)).await;
        assert!(!canvas.actor.result().await.1);
        canvas.actor.send(json!({"type": "host_tool_cancel", "id": "x", "targetId": "one"})).await;
        canvas.actor.finish(&prompt).await;
        while see(&mut canvas.viewport, "mood").await["mood"] != "idle" {}
        assert_eq!(canvas.hub.stage().current().unwrap().things.len(), 1);
    }
}
