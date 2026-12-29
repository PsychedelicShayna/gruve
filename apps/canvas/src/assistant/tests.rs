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
        for expected in ["set_host_tools", "get_state", "set_event_filter"] {
            let command = self.receive().await;
            assert_eq!(command["type"], expected);
            self.send(json!({"type": "response", "id": command["id"], "success": true, "data": {"dumpTools": []}}))
                .await;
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
    Utterance { text: text.into(), pointed: vec![], view: None }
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
    assistant.say(Utterance { text: "make this one red".into(), pointed, view: None });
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
    for id in ["tools", "state", "events"] {
        hears.next_line().await.unwrap();
        let response = json!({"type": "response", "id": id, "success": true, "data": {"dumpTools": []}});
        says.write_all(format!("{response}\n").as_bytes()).await.unwrap();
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

// ---------- what the assistant may do ----------

use crate::permissions::{self, Kind};
use tools::Picture;

/// The calls that a tool of the tests carried out, by the mark each call has.
static RAN: Mutex<Vec<String>> = Mutex::new(vec![]);
/// Those that have not answered yet.
static KEPT: Mutex<Vec<(String, Finish)>> = Mutex::new(vec![]);

fn ran(mark: &str) -> bool {
    RAN.lock().unwrap().iter().any(|other| other == mark)
}

fn kept(mark: &str) -> Finish {
    let mut kept = KEPT.lock().unwrap();
    let i = kept.iter().position(|(other, _)| other == mark).expect("it was not kept");
    kept.remove(i).1
}

/// A tool that only notes that it ran, and answers as its `then` says.
fn probe(name: &'static str, needs: fn(&Value) -> (Operation, String)) -> ToolSpec {
    let run = |_: &Host, arguments: Value, finish: Finish| {
        let mark = arguments["mark"].as_str().unwrap_or_default().to_owned();
        RAN.lock().unwrap().push(mark.clone());
        match arguments["then"].as_str() {
            Some("keep") => KEPT.lock().unwrap().push((mark, finish)),
            Some("drop") => drop(finish),
            Some("picture") => {
                let pictures = vec![Picture { mime: "image/png", base64: "aGVsbG8=".into() }];
                finish.done(Ok(Reply { text: "A picture.".into(), pictures }));
            }
            _ => finish.done(Ok(format!("ran {mark}").into())),
        }
    };
    ToolSpec { name, description: "For a test.", parameters: json!({"type": "object"}), needs, run: Run::Host(run) }
}

/// One tool for each kind of grant besides painting.
fn probes() -> Vec<ToolSpec> {
    let mut all = tools::all();
    all.extend([
        probe("read_canvas", |arguments| {
            (Operation::ReadCanvas, arguments["name"].as_str().unwrap_or_default().into())
        }),
        probe("fetch", |_| (Operation::Fetch, String::new())),
        probe("run", |_| (Operation::Run, String::new())),
        probe("message", |_| (Operation::Message, String::new())),
    ]);
    all
}

/// A conversation under these grants, with the tools of the tests. Returns the names of the tools it was offered.
async fn start_under(
    grants: &[(Kind, Decision)],
) -> (Arc<Hub>, Arc<Authority>, Assistant, Actor, Receiver<Arc<str>>, Vec<String>) {
    let hub = Arc::new(Hub::open(None).unwrap());
    let authority = Authority::quick(hub.clone());
    grants.iter().for_each(|(kind, level)| authority.set(*kind, *level));
    let (neopi, mut actor) = connection();
    let connection = Mutex::new(Some(neopi));
    let viewport = hub.watch().1;
    let connect = move || connection.lock().unwrap().take().ok_or_else(|| anyhow::anyhow!("it is gone"));
    let assistant = Assistant::over(hub.clone(), None, authority.clone(), probes(), connect);
    let offered = actor.offered().await;
    (hub, authority, assistant, actor, viewport, offered)
}

fn names(command: &Value) -> Vec<String> {
    assert_eq!(command["type"], "set_host_tools");
    command["tools"].as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap().to_owned()).collect()
}

impl Actor {
    /// Gets ready the way NeoPi does. Returns the names of the tools it is given.
    async fn offered(&mut self) -> Vec<String> {
        self.send(json!({"type": "ready"})).await;
        let tools = self.receive().await;
        self.send(json!({"type": "response", "id": tools["id"], "success": true})).await;
        let state = self.receive().await;
        assert_eq!((&state["type"], &state["includeDump"]), (&json!("get_state"), &json!(true)));
        // As NeoPi answers it: the tools of the canvas are among those it has.
        let has: Vec<_> = names(&tools).into_iter().map(|name| json!({"name": name})).collect();
        self.send(json!({"type": "response", "id": state["id"], "success": true, "data": {"dumpTools": has}})).await;
        let events = self.receive().await;
        assert_eq!(events["type"], "set_event_filter");
        self.send(json!({"type": "response", "id": events["id"], "success": true})).await;
        names(&tools)
    }

    async fn call(&mut self, id: &str, tool: &str, arguments: Value) {
        self.send(json!({"type": "host_tool_call", "id": id, "toolName": tool, "arguments": arguments})).await;
    }

    /// The answer to a call: its number, its text and whether it is an error.
    async fn answer(&mut self) -> (String, String, bool) {
        let answer = self.receive().await;
        assert_eq!(answer["type"], "host_tool_result", "{answer}");
        let text = |value: &Value| value.as_str().unwrap().to_owned();
        (text(&answer["id"]), text(&answer["result"]["content"][0]["text"]), answer["isError"] == true)
    }

    /// The answer to a call, past the tools it is offered anew when the policy changes.
    async fn answer_after_offers(&mut self) -> (String, String, bool) {
        loop {
            let frame = self.receive().await;
            if frame["type"] != "set_host_tools" {
                let text = |value: &Value| value.as_str().unwrap().to_owned();
                return (text(&frame["id"]), text(&frame["result"]["content"][0]["text"]), frame["isError"] == true);
            }
        }
    }

    /// Nothing more was sent. Whatever the canvas does about what came before has been done when it answers this.
    async fn nothing_but_a_look(&mut self) {
        self.call("look", "canvas_look", json!({})).await;
        assert_eq!(self.answer().await.0, "look");
    }
}

fn paint(text: &str) -> Value {
    json!({"edits": [{"op": "open", "surface": "s", "module": "board"}, {"kind": "note", "id": text, "text": text}]})
}

fn notes(hub: &Hub) -> usize {
    hub.stage().current().map_or(0, |surface| surface.things.len())
}

#[tokio::test]
async fn out_of_the_box_the_assistant_gets_painting_and_looking_and_nothing_else() {
    let (.., offered) = start_under(&[]).await;
    assert_eq!(offered, ["canvas_paint", "canvas_look"]);
}

#[tokio::test]
async fn a_tool_that_was_not_granted_is_refused_and_does_not_run() {
    let (_hub, _authority, assistant, mut actor, _viewport, _) = start_under(&[]).await;
    assistant.say(say("hello"));
    actor.receive().await;
    // It was never offered these, and calls them all the same.
    for (tool, kind) in [("read_canvas", "canvases"), ("fetch", "external"), ("run", "shell"), ("message", "messages")]
    {
        let mark = format!("refused-{tool}");
        actor.call(tool, tool, json!({"mark": mark, "name": "budget"})).await;
        let (id, text, is_error) = actor.answer().await;
        assert_eq!((id.as_str(), is_error), (tool, true));
        assert_eq!(
            text,
            format!(
                "Not allowed: the person has not granted {kind}. Nothing was done. Say so in one sentence and do not try another way."
            )
        );
        assert!(!ran(&mark), "{tool} ran");
    }
}

#[tokio::test]
async fn an_assistant_that_may_not_paint_changes_nothing_and_shows_nothing() {
    let (hub, _authority, assistant, mut actor, mut viewport, offered) =
        start_under(&[(Kind::Paint, Decision::Deny)]).await;
    assert_eq!(offered, ["canvas_look"]);
    assistant.say(say("draw"));
    actor.receive().await;
    actor.update(0, json!({"type": "toolcall_start", "block": {"name": "canvas_paint"}})).await;
    actor.update(0, json!({"type": "toolcall_delta", "delta": &EDITS[..EDITS.len() - 2]})).await;
    actor.call("c", "canvas_paint", serde_json::from_str(EDITS).unwrap()).await;
    let (_, text, is_error) = actor.answer().await;
    assert!(is_error && text.starts_with("Not allowed: the person has not granted paint."), "{text}");
    assert!(hub.stage().surfaces.is_empty());
    // Not even a draft of it was shown.
    while let Ok(message) = viewport.try_recv() {
        let message: Value = serde_json::from_str(&message).unwrap();
        assert!(message["type"] != "stage" || message["shown"].as_array().unwrap().is_empty(), "{message}");
    }
    // Looking is always allowed.
    actor.call("l", "canvas_look", json!({})).await;
    assert!(!actor.answer().await.2);
}

#[tokio::test]
async fn a_question_is_asked_before_painting_and_the_answer_decides() {
    let (hub, authority, assistant, mut actor, mut viewport, offered) =
        start_under(&[(Kind::Paint, Decision::Ask)]).await;
    assert_eq!(offered, ["canvas_paint", "canvas_look"]);
    assistant.say(say("draw"));
    actor.receive().await;
    let answer = |id: u64, answer: &str| authority.request(permissions::Request::Answer { id, answer: answer.into() });

    // Nothing shows while it writes, and nothing is painted while the question is open.
    actor.update(0, json!({"type": "toolcall_start", "block": {"name": "canvas_paint"}})).await;
    actor.update(0, json!({"type": "toolcall_delta", "delta": &EDITS[..EDITS.len() - 2]})).await;
    actor.nothing_but_a_look().await;
    while let Ok(message) = viewport.try_recv() {
        let message: Value = serde_json::from_str(&message).unwrap();
        assert!(message["type"] != "stage" || message["shown"].as_array().unwrap().is_empty(), "{message}");
    }
    actor.call("one", "canvas_paint", paint("one")).await;
    let ask = see(&mut viewport, "ask").await;
    assert_eq!(ask, json!({"type": "ask", "id": 1, "kind": "paint", "text": "May the assistant paint on the canvas?"}));
    actor.nothing_but_a_look().await;
    assert_eq!(notes(&hub), 0);

    // Yes for this once: it is painted, and the next call is asked about again.
    answer(1, "once");
    assert_eq!(actor.answer().await, ("one".into(), "Done. New: #1 one.".into(), false));
    assert_eq!(see(&mut viewport, "ask").await["done"], true);
    actor.call("two", "canvas_paint", paint("two")).await;
    assert_eq!(see(&mut viewport, "ask").await["id"], 2);
    assert_eq!(notes(&hub), 1);

    // No: the assistant hears it, and nothing changes.
    answer(2, "no");
    let (id, text, is_error) = actor.answer().await;
    assert_eq!((id.as_str(), text.as_str(), is_error), ("two", DECLINED, true));
    assert_eq!(notes(&hub), 1);
    assert_eq!(see(&mut viewport, "ask").await, json!({"type": "ask", "id": 2, "done": true}));

    // Always: this call is painted, and the next one without a question.
    actor.call("three", "canvas_paint", paint("three")).await;
    assert_eq!(see(&mut viewport, "ask").await["id"], 3);
    answer(3, "always");
    assert!(!actor.answer().await.2);
    actor.call("four", "canvas_paint", paint("four")).await;
    assert_eq!(actor.answer().await, ("four".into(), "Done. New: #3 four.".into(), false));
    assert_eq!(notes(&hub), 3);
}

#[tokio::test]
async fn words_that_answer_the_question_do_not_reach_the_assistant() {
    let (hub, _authority, assistant, mut actor, mut viewport, _) = start_under(&[(Kind::Paint, Decision::Ask)]).await;
    // Without a question, "yes" is for the assistant.
    assistant.say(say("yes"));
    assert_eq!(see(&mut viewport, "heard").await["taken"], true);
    assert!(actor.receive().await["message"].as_str().unwrap().ends_with("The person says: yes"));

    actor.call("one", "canvas_paint", paint("one")).await;
    see(&mut viewport, "ask").await;
    assistant.say(say("Yes, please."));
    // They are shown as heard, and what is pointed at stays for the words the assistant does get.
    assert_eq!(see(&mut viewport, "heard").await, json!({"type": "heard", "text": "Yes, please."}));
    // The next thing the assistant gets is the result, and no prompt.
    assert_eq!(actor.answer().await, ("one".into(), "Done. New: #1 one.".into(), false));
    assert_eq!(notes(&hub), 1);

    // A sentence that only begins like an answer is for the assistant, and the question stays.
    actor.call("two", "canvas_paint", paint("two")).await;
    see(&mut viewport, "ask").await;
    assistant.say(say("no, make it red instead"));
    assert!(actor.receive().await["message"].as_str().unwrap().ends_with("The person says: no, make it red instead"));
    assistant.say(say("never"));
    assert_eq!(actor.answer().await, ("two".into(), DECLINED.into(), true));
    assert_eq!(notes(&hub), 1);
    // And that was for good.
    actor.call("three", "canvas_paint", paint("three")).await;
    assert!(actor.answer().await.1.starts_with("Not allowed: the person has not granted paint."));
}

#[tokio::test]
async fn while_the_canvas_speaks_a_yes_is_not_counted_and_a_no_is() {
    let hub = Arc::new(Hub::open(None).unwrap());
    let authority = Authority::quick(hub.clone());
    authority.set(Kind::Paint, Decision::Ask);
    // An engine that never gets to the end of a sentence.
    let endless = ["sh", "-c", "echo READY; sleep 20"].map(String::from).into();
    let voice = Arc::new(Voice::start(hub.clone(), endless));
    let (neopi, mut actor) = connection();
    let connection = Mutex::new(Some(neopi));
    let mut viewport = hub.watch().1;
    let connect = move || connection.lock().unwrap().take().ok_or_else(|| anyhow::anyhow!("it is gone"));
    let assistant = Assistant::over(hub.clone(), Some(voice.clone()), authority, probes(), connect);
    actor.offered().await;
    assistant.say(say("draw"));
    actor.receive().await;
    actor.update(0, json!({"type": "text_delta", "delta": "Shall I paint? Say yes. "})).await;
    actor.call("one", "canvas_paint", paint("one")).await;
    see(&mut viewport, "ask").await;
    assert!(voice.busy());
    // A microphone could have heard the canvas say it. The person is told, and the assistant is not bothered.
    assistant.say(say("yes"));
    assert!(see(&mut viewport, "problem").await["text"].as_str().unwrap().contains("not counted"));
    actor.nothing_but_a_look().await;
    assert_eq!(notes(&hub), 0);
    // A no is safe, whoever said it.
    assistant.say(say("no"));
    let (id, text, is_error) = actor.answer().await;
    assert_eq!((id.as_str(), text.as_str(), is_error), ("one", DECLINED, true));
    assert_eq!(notes(&hub), 0);
}

#[tokio::test]
async fn a_yes_is_for_one_call_and_does_not_outlive_a_no_set_since() {
    let (hub, authority, assistant, mut actor, mut viewport, _) = start_under(&[(Kind::Paint, Decision::Ask)]).await;
    assistant.say(say("draw"));
    actor.receive().await;
    let answer = |id: u64, answer: &str| authority.request(permissions::Request::Answer { id, answer: answer.into() });

    // Two calls that are alike in everything the policy knows: each has its own question.
    actor.call("one", "canvas_paint", paint("one")).await;
    actor.call("two", "canvas_paint", paint("two")).await;
    assert_eq!(see(&mut viewport, "ask").await["id"], 1);
    actor.nothing_but_a_look().await;
    answer(1, "once");
    assert_eq!(actor.answer().await.0, "one");
    assert_eq!(see(&mut viewport, "ask").await["done"], true);
    assert_eq!(see(&mut viewport, "ask").await["id"], 2);
    actor.nothing_but_a_look().await;
    assert_eq!(notes(&hub), 1);

    // Yes, and painting is switched off before the conversation gets to it: the no is the later word.
    answer(2, "once");
    authority.set(Kind::Paint, Decision::Deny);
    let (id, text, is_error) = actor.answer_after_offers().await;
    assert!(id == "two" && is_error && text.starts_with("Not allowed: the person has not granted paint."), "{text}");
    assert_eq!(notes(&hub), 1);

    // Allowed for a blink and denied again while a call waits: nobody said yes, so it is not painted.
    authority.set(Kind::Paint, Decision::Ask);
    actor.call("three", "canvas_paint", paint("three")).await;
    while see(&mut viewport, "ask").await["id"] != 3 {}
    authority.set(Kind::Paint, Decision::Allow);
    authority.set(Kind::Paint, Decision::Deny);
    let (id, text, is_error) = actor.answer_after_offers().await;
    assert!(id == "three" && is_error && text.starts_with("Not allowed"), "{text}");
    assert_eq!(notes(&hub), 1);
}

#[tokio::test]
async fn a_draft_leaves_when_painting_is_no_longer_simply_allowed() {
    let (hub, authority, assistant, mut actor, mut viewport, _) = start_under(&[]).await;
    assistant.say(say("draw"));
    actor.receive().await;
    actor.update(0, json!({"type": "toolcall_start", "block": {"name": "canvas_paint"}})).await;
    actor.update(0, json!({"type": "toolcall_delta", "delta": &EDITS[..EDITS.len() - 30]})).await;
    while see(&mut viewport, "stage").await["shown"].as_array().unwrap().is_empty() {}
    authority.set(Kind::Paint, Decision::Ask);
    while !see(&mut viewport, "stage").await["shown"].as_array().unwrap().is_empty() {}
    // What it goes on writing does not show either.
    actor.update(0, json!({"type": "toolcall_delta", "delta": &EDITS[EDITS.len() - 30..EDITS.len() - 2]})).await;
    actor.nothing_but_a_look().await;
    while let Ok(message) = viewport.try_recv() {
        let message: Value = serde_json::from_str(&message).unwrap();
        assert!(message["type"] != "stage" || message["shown"].as_array().unwrap().is_empty(), "{message}");
    }
    assert!(hub.stage().surfaces.is_empty());
}

#[tokio::test]
async fn an_assistant_with_tools_of_its_own_is_not_talked_to() {
    let lists = [
        json!({"dumpTools": [{"name": "canvas_paint"}, {"name": "bash"}]}),
        json!({}),
        // What cannot be understood says nothing: an entry without a name, one that is no word, a bare word.
        json!({"dumpTools": [{"name": "canvas_paint"}, {}]}),
        json!({"dumpTools": [{"name": 7}]}),
        json!({"dumpTools": ["canvas_paint"]}),
    ];
    for has in lists {
        let (hub, assistant, mut actor, mut viewport) = start();
        actor.send(json!({"type": "ready"})).await;
        let tools = actor.receive().await;
        actor.send(json!({"type": "response", "id": tools["id"], "success": true})).await;
        let state = actor.receive().await;
        actor.send(json!({"type": "response", "id": state["id"], "success": true, "data": has})).await;
        let problem = see(&mut viewport, "problem").await["text"].as_str().unwrap().to_owned();
        assert!(problem.contains("could not start"), "{problem}");
        assert_eq!(problem.contains("(bash)"), has["dumpTools"][1]["name"] == "bash", "{problem}");
        // Words are given back and never reach it.
        assistant.say(say("hello"));
        assert_eq!(see(&mut viewport, "unsaid").await["text"], "hello");
        assert!(hub.stage().surfaces.is_empty());
    }
}

#[tokio::test]
async fn a_tool_that_was_not_handed_over_is_not_one_the_assistant_may_have() {
    // Reading other canvases is denied, so its tool is withheld. An assistant that has it all the same has it on its own.
    let hub = Arc::new(Hub::open(None).unwrap());
    let authority = Authority::quick(hub.clone());
    let (neopi, mut actor) = connection();
    let connection = Mutex::new(Some(neopi));
    let mut viewport = hub.watch().1;
    let connect = move || connection.lock().unwrap().take().ok_or_else(|| anyhow::anyhow!("it is gone"));
    let _assistant = Assistant::over(hub.clone(), None, authority, probes(), connect);
    actor.send(json!({"type": "ready"})).await;
    let tools = actor.receive().await;
    assert!(!names(&tools).contains(&"read_canvas".to_owned()));
    actor.send(json!({"type": "response", "id": tools["id"], "success": true})).await;
    let state = actor.receive().await;
    let has = json!({"dumpTools": [{"name": "canvas_paint"}, {"name": "read_canvas"}]});
    actor.send(json!({"type": "response", "id": state["id"], "success": true, "data": has})).await;
    let problem = see(&mut viewport, "problem").await["text"].as_str().unwrap().to_owned();
    assert!(problem.contains("could not start") && problem.contains("(read_canvas)"), "{problem}");
}

#[tokio::test]
async fn a_stop_right_after_a_yes_still_comes_first() {
    let (hub, authority, assistant, mut actor, mut viewport, _) = start_under(&[(Kind::Paint, Decision::Ask)]).await;
    assistant.say(say("draw"));
    actor.receive().await;
    actor.call("one", "canvas_paint", paint("one")).await;
    assert_eq!(see(&mut viewport, "ask").await["id"], 1);
    // The yes has left its question, and the stop comes before the conversation has got to either.
    authority.request(permissions::Request::Answer { id: 1, answer: "once".into() });
    assistant.stop(None);
    assert_eq!(actor.answer().await, ("one".into(), STOPPED.into(), true));
    assert_eq!(actor.receive().await["type"], "abort_and_restore_queue");
    assert_eq!(notes(&hub), 0);
}

#[tokio::test]
async fn a_live_paint_that_waited_is_let_through_by_nothing_once_it_is_out_of_date() {
    let (hub, authority, assistant, mut actor, mut viewport, _) = start_under(&[(Kind::Paint, Decision::Ask)]).await;
    hub.edit(serde_json::from_str::<Value>(EDITS).unwrap()["edits"].as_array().unwrap()).unwrap();
    let (caller, mut own) = call_up(&assistant, &mut actor).await;
    assistant.point(vec![Pointed { surface: "s".into(), id: "a".into(), part: None }], caller);
    tokio::time::sleep(Duration::from_millis(50)).await;
    actor.delegate("Make this red").await;
    assert_eq!(told(&mut own).await["is"], "taken");
    // Two calls that were written without knowing what "this" is. Then a look tells it.
    let red = || json!({"surface": "s", "edits": [{"op": "set", "id": "a", "color": "rose"}]});
    actor.call("one", PAINT, red()).await;
    actor.call("two", PAINT, red()).await;
    assert_eq!(see(&mut viewport, "ask").await["id"], 1);
    actor.nothing_but_a_look().await;
    // "Always" is a yes to the first and leaves the second to the policy. Neither is what the person saw answered.
    authority.request(permissions::Request::Answer { id: 1, answer: "always".into() });
    let mut refused = vec![];
    for _ in 0..2 {
        let (id, text, is_error) = actor.answer_after_offers().await;
        assert!(is_error && text == UNINFORMED, "{text}");
        refused.push(id);
    }
    refused.sort();
    assert_eq!(refused, ["one", "two"]);
    assert!(hub.stage().surface("s").unwrap().thing("a").unwrap().props.get("color").is_none());
}

#[tokio::test]
async fn stopping_takes_the_question_away_and_nothing_is_painted() {
    let (hub, authority, assistant, mut actor, mut viewport, _) = start_under(&[(Kind::Paint, Decision::Ask)]).await;
    assistant.say(say("draw"));
    actor.receive().await;
    actor.call("one", "canvas_paint", paint("one")).await;
    assert_eq!(see(&mut viewport, "ask").await["id"], 1);
    assistant.say(say("stop"));
    assert_eq!(actor.answer().await, ("one".into(), STOPPED.into(), true));
    assert_eq!(actor.receive().await["type"], "abort_and_restore_queue");
    assert_eq!(see(&mut viewport, "ask").await, json!({"type": "ask", "id": 1, "done": true}));
    // An answer that comes late is for nothing.
    authority.request(permissions::Request::Answer { id: 1, answer: "always".into() });
    assert_eq!(authority.authorize(Operation::Paint, ""), Decision::Ask);
    assert_eq!(notes(&hub), 0);
}

#[tokio::test]
async fn a_question_does_not_outlive_the_answer_it_belongs_to() {
    let (hub, authority, assistant, mut actor, mut viewport, _) = start_under(&[(Kind::Paint, Decision::Ask)]).await;
    assistant.say(say("draw"));
    let prompt = actor.receive().await;
    actor.call("one", "canvas_paint", paint("one")).await;
    assert_eq!(see(&mut viewport, "ask").await["id"], 1);
    // The assistant ends its answer without a word about the call.
    actor.finish(&prompt).await;
    assert_eq!(see(&mut viewport, "ask").await, json!({"type": "ask", "id": 1, "done": true}));
    authority.request(permissions::Request::Answer { id: 1, answer: "once".into() });
    while see(&mut viewport, "mood").await["mood"] != "idle" {}
    assert_eq!(notes(&hub), 0);
}

#[tokio::test]
async fn a_call_the_assistant_gave_up_is_neither_asked_about_nor_answered() {
    let (hub, authority, assistant, mut actor, mut viewport, _) =
        start_under(&[(Kind::Paint, Decision::Ask), (Kind::Canvases, Decision::Allow)]).await;
    assistant.say(say("draw"));
    actor.receive().await;
    actor.call("one", "canvas_paint", paint("one")).await;
    assert_eq!(see(&mut viewport, "ask").await["id"], 1);
    actor.send(json!({"type": "host_tool_cancel", "id": "x", "targetId": "one"})).await;
    assert_eq!(see(&mut viewport, "ask").await, json!({"type": "ask", "id": 1, "done": true}));
    authority.request(permissions::Request::Answer { id: 1, answer: "once".into() });

    // The same for a tool that is still at work: what it comes to later is thrown away.
    actor.call("two", "read_canvas", json!({"mark": "given-up", "then": "keep"})).await;
    actor.nothing_but_a_look().await;
    let finish = kept("given-up");
    assert!(!finish.cancelled());
    actor.send(json!({"type": "host_tool_cancel", "id": "y", "targetId": "two"})).await;
    actor.nothing_but_a_look().await;
    assert!(finish.cancelled());
    finish.done(Ok("too late".into()));
    actor.nothing_but_a_look().await;
    assert_eq!(notes(&hub), 0);
}

#[tokio::test]
async fn a_tool_can_answer_later_and_with_a_picture() {
    let (_hub, _authority, assistant, mut actor, _viewport, offered) =
        start_under(&[(Kind::Canvases, Decision::Allow)]).await;
    assert_eq!(offered, ["canvas_paint", "canvas_look", "read_canvas"]);
    assistant.say(say("look at the budget"));
    actor.receive().await;

    actor.call("now", "read_canvas", json!({"mark": "now"})).await;
    assert_eq!(actor.answer().await, ("now".into(), "ran now".into(), false));

    // The conversation goes on while one is at work, and its answer comes when it has one.
    actor.call("later", "read_canvas", json!({"mark": "later", "then": "keep"})).await;
    actor.nothing_but_a_look().await;
    assert!(ran("later"));
    kept("later").done(Ok("at last".into()));
    assert_eq!(actor.answer().await, ("later".into(), "at last".into(), false));

    actor.call("picture", "read_canvas", json!({"mark": "picture", "then": "picture"})).await;
    let answer = actor.receive().await;
    assert_eq!(
        answer["result"]["content"],
        json!([{"type": "text", "text": "A picture."}, {"type": "image", "data": "aGVsbG8=", "mimeType": "image/png"}])
    );
    assert_eq!(answer["isError"], false);

    // One that forgets to answer has failed, so that the assistant never waits for nothing.
    actor.call("dropped", "read_canvas", json!({"mark": "dropped", "then": "drop"})).await;
    assert_eq!(actor.answer().await, ("dropped".into(), "The tool gave no answer.".into(), true));
    // And one that fails says why.
    actor.call("failed", "read_canvas", json!({"mark": "failed", "then": "keep"})).await;
    actor.nothing_but_a_look().await;
    kept("failed").done(Err("there is no such canvas".into()));
    assert_eq!(actor.answer().await, ("failed".into(), "there is no such canvas".into(), true));
}

#[tokio::test]
async fn the_assistant_has_a_tool_only_as_long_as_its_kind_is_granted() {
    let (_hub, authority, assistant, mut actor, mut viewport, offered) = start_under(&[]).await;
    assert_eq!(offered, ["canvas_paint", "canvas_look"]);
    assistant.say(say("hello"));
    actor.receive().await;

    authority.set(Kind::Canvases, Decision::Ask);
    assert_eq!(names(&actor.receive().await), ["canvas_paint", "canvas_look", "read_canvas"]);
    // An answer that is remembered changes the policy, but not what is offered.
    actor.call("one", "read_canvas", json!({"mark": "granted", "name": "budget"})).await;
    let ask = see(&mut viewport, "ask").await;
    assert_eq!(ask["text"], "May the assistant read the canvas “budget”?");
    authority.request(permissions::Request::Answer { id: 1, answer: "always".into() });
    assert_eq!(actor.answer().await, ("one".into(), "ran granted".into(), false));

    authority.set(Kind::Canvases, Decision::Deny);
    assert_eq!(names(&actor.receive().await), ["canvas_paint", "canvas_look"]);
    // It may still think it has the tool. Then it is refused, whatever was remembered.
    actor.call("two", "read_canvas", json!({"mark": "revoked", "name": "budget"})).await;
    let (_, text, is_error) = actor.answer().await;
    assert!(is_error && text.starts_with("Not allowed: the person has not granted canvases."), "{text}");
    assert!(ran("granted") && !ran("revoked"));
}
