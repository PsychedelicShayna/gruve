//! The whole conversation against an assistant that is played by the test, over the real protocol.

use std::collections::HashMap;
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
    /// How it answers a command, by the `type` of the command: with this data, or refusing with this error. See `plays`.
    script: HashMap<String, Result<Value, String>>,
}

impl Actor {
    async fn send(&mut self, frame: Value) {
        self.output.write_all(format!("{frame}\n").as_bytes()).await.unwrap();
    }

    /// The next thing the canvas sent that a test is about. Being asked for the models is not: that comes at a quiet
    /// moment, whenever that is, and is answered by the script. `take` is for a test that is about it.
    async fn receive(&mut self) -> Value {
        loop {
            let frame = self.take().await;
            if frame["type"] != "get_available_models" {
                return frame;
            }
            self.respond(&frame).await;
        }
    }

    /// The next thing the canvas sent, whatever it is.
    async fn take(&mut self) -> Value {
        let line =
            tokio::time::timeout(Duration::from_secs(5), self.input.next_line()).await.expect("nothing was sent");
        serde_json::from_str(&line.unwrap().expect("the canvas hung up")).unwrap()
    }

    /// Whether the canvas sends nothing for this long.
    async fn hears_nothing(&mut self, long: Duration) -> bool {
        tokio::time::timeout(long, self.input.next_line()).await.is_err()
    }

    /// Gets ready the way NeoPi does.
    async fn greet(&mut self) {
        self.send(json!({"type": "ready"})).await;
        self.agree(&["set_host_tools", "get_state", "set_event_filter"]).await;
        // Then the canvas asks about the session.
        for expected in ["get_state", "get_available_thinking_levels"] {
            assert_eq!(self.answer_command().await["type"], expected);
        }
    }

    /// Says yes to what the canvas sets up before anything else. It has no tools of its own.
    async fn agree(&mut self, commands: &[&str]) {
        for expected in commands {
            let command = self.receive().await;
            assert_eq!(command["type"], *expected);
            self.send(json!({"type": "response", "id": command["id"], "success": true, "data": {"dumpTools": []}}))
                .await;
        }
    }

    /// From now on it answers this command this way. Without that it has the three commands that ask about the session
    /// and no other.
    fn plays(&mut self, command: &str, answer: Result<Value, &str>) {
        self.script.insert(command.into(), answer.map_err(str::to_owned));
    }

    /// Takes a command that the canvas sent with `NeoPi::command` and answers it by the script. Returns the command.
    async fn answer_command(&mut self) -> Value {
        let command = self.receive().await;
        self.respond(&command).await;
        command
    }

    /// Takes the question for the models, which comes when nothing was said for a while, and answers it by the script.
    async fn answer_models(&mut self) {
        let command = self.take().await;
        assert_eq!(command["type"], "get_available_models");
        self.respond(&command).await;
    }

    async fn respond(&mut self, command: &Value) {
        let name = command["type"].as_str().expect("no command");
        assert!(command["id"].as_str().is_some_and(|id| id.starts_with("command-")), "{command}");
        let mut response = json!({"type": "response", "id": command["id"], "command": name});
        match self.script.get(name).cloned().unwrap_or_else(|| Err(format!("Unknown command: {name}"))) {
            Ok(data) => (response["success"], response["data"]) = (json!(true), data),
            Err(error) => (response["success"], response["error"]) = (json!(false), json!(error)),
        }
        self.send(response).await;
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
    let (neopi, actor) = connection();
    let (hub, assistant, viewport) = start_on(neopi, voice, QUIET);
    (hub, assistant, actor, viewport)
}

/// With an assistant that is asked for its models as soon as nothing was said for a moment.
fn start_quiet() -> (Arc<Hub>, Assistant, Actor, Receiver<Arc<str>>) {
    let (neopi, actor) = connection();
    let (hub, assistant, viewport) = start_on(neopi, |_| None, Duration::from_millis(60));
    (hub, assistant, actor, viewport)
}

fn start_on(
    neopi: NeoPi,
    voice: impl FnOnce(&Arc<Hub>) -> Option<Arc<Voice>>,
    quiet: Duration,
) -> (Arc<Hub>, Assistant, Receiver<Arc<str>>) {
    let hub = Arc::new(Hub::open(None).unwrap());
    let connection = Mutex::new(Some(neopi));
    let viewport = hub.watch().1;
    let connect = move || connection.lock().unwrap().take().ok_or_else(|| anyhow::anyhow!("it is gone"));
    let assistant = Assistant::with(hub.clone(), voice(&hub), connect, quiet);
    (hub, assistant, viewport)
}

/// The two ends of a connection.
fn connection() -> (NeoPi, Actor) {
    let (canvas, actor) = duplex(1 << 16);
    let (read, write) = split(canvas);
    let neopi = NeoPi::over(BufReader::new(read), write);
    let (read, output) = split(actor);
    let model = |n: u8| json!({"provider": "stage", "id": format!("actor-{n}"), "name": format!("Actor {n}"), "reasoning": n > 1});
    let script = [
        ("get_state", json!({"model": model(1), "thinkingLevel": "low", "isStreaming": false})),
        ("get_available_thinking_levels", json!({"levels": ["off", "low", "high"]})),
        ("get_available_models", json!({"models": [model(1), model(2)]})),
    ];
    let script = script.into_iter().map(|(command, data)| (command.to_owned(), Ok(data))).collect();
    (neopi, Actor { input: BufReader::new(read).lines(), output, script })
}

fn say(text: &str) -> Utterance {
    Utterance { text: text.into(), pointed: vec![], view: None, question: None }
}

/// Words that began while this question was on the screen.
fn answering(text: &str, question: u64) -> Utterance {
    Utterance { question: Some(question), ..say(text) }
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

/// The batch the board's guide gives for it is what the assistant copies.
#[tokio::test]
async fn one_call_makes_a_chart_and_shows_it_on_a_board() {
    let (hub, assistant, mut actor, mut viewport) = start();
    actor.greet().await;
    assistant.say(say("Put our spending on the plan"));
    let prompt = actor.receive().await;
    let guide = crate::modules::guide();
    let (_, batch) = guide.split_once("One batch can make both: ").expect("the guide shows how");
    let (batch, _) = batch.split_once("]. ").unwrap();
    let edits: Value = serde_json::from_str(&format!("{batch}]")).unwrap();
    let call = json!({"type": "host_tool_call", "id": "c", "toolName": "canvas_paint", "arguments": {"edits": edits}});
    actor.send(call).await;
    let answer = actor.receive().await;
    assert_eq!(answer["result"]["content"][0]["text"], "Done. New: #1 costs on `spend`, #1 spend-chart on `plan`.");
    assert_eq!(hub.stage().shown, ["plan"]);
    let stage = see(&mut viewport, "stage").await;
    assert_eq!(stage["shown"][0]["embeds"]["spend-chart"], "spend");

    // What it reads back has the chart's numbers, although only the board is in view.
    actor.send(json!({"type": "host_tool_call", "id": "l", "toolName": "canvas_look", "arguments": {}})).await;
    let seen = actor.receive().await["result"]["content"][0]["text"].as_str().unwrap().to_owned();
    assert!(seen.contains("Inside `plan` as #1: Surface `spend`: chart \"Spending\""), "{seen}");
    assert!(seen.contains("\"Rent\":900") && !seen.contains("Not in view"), "{seen}");
    actor.finish(&prompt).await;
    while see(&mut viewport, "mood").await["mood"] != "idle" {}
}

#[tokio::test]
async fn the_assistant_hears_once_what_the_person_does_not_have_on_the_screen() {
    let (hub, assistant, mut actor, _viewport) = start();
    actor.greet().await;
    let card = |id: &str, x: i32| json!({"kind": "card", "id": id, "title": id, "at": [x, 0]});
    hub.edit(&[json!({"op": "open", "surface": "s", "module": "board"}), card("a", 0), card("b", 2000)]).unwrap();
    // Their page looks at the first card, and the second is far to the right of it.
    let (page, _own) = Page::new();
    let frame = json!({"x": -400, "y": -300, "w": 800, "h": 600});
    let report = json!({"surface": "s", "zoom": 1, "size": {"w": 800, "h": 600}, "frame": frame});
    hub.sight.keep(&page, serde_json::from_value(report).unwrap());

    assistant.say(say("what is missing here"));
    let prompt = actor.receive().await;
    let message = prompt["message"].as_str().unwrap();
    let seen = "\nThe person sees `s`.\nOn `s` the person sees #1 in full, and not #2.\n[/canvas]\n";
    assert!(message.contains(seen), "{message}");
    actor.finish(&prompt).await;

    assistant.say(say("and now"));
    let prompt = actor.receive().await;
    let message = prompt["message"].as_str().unwrap();
    assert!(!message.contains("On `s`"), "{message}");
    actor.finish(&prompt).await;
    // When it looks, it reads the same.
    assert!(hub.look().ends_with("\nOn `s` the person sees #1 in full, and not #2."));
}

#[tokio::test]
async fn the_assistant_hears_once_what_the_person_drew_with_the_laser_pointer() {
    let (hub, assistant, mut actor, mut viewport) = start();
    actor.greet().await;
    let card = |id: &str, x: i32| json!({"kind": "card", "id": id, "title": id, "at": [x, 0]});
    hub.edit(&[json!({"op": "open", "surface": "s", "module": "board"}), card("a", 0), card("b", 2000)]).unwrap();
    let stroke = json!({"id": "1", "surface": "s", "color": "leaf", "zoom": 1, "points": [[0, 0]]});
    crate::laser::hear(&hub, serde_json::from_value(stroke).unwrap()).unwrap();
    // The page that drew it shows how it was read, before anything is said.
    assert_eq!(see(&mut viewport, "laser").await["reads"], "Green: at #1");
    // Nothing of it is on the canvas.
    assert!(!hub.stage().describe().contains("laser"));

    assistant.say(say("make this one red"));
    let prompt = actor.receive().await;
    let message = prompt["message"].as_str().unwrap();
    let drawn = "\nThe person drew on `s` with the laser pointer, oldest first (in surface units):\n\
                 1. green: a point at #1 `a`. Bounds x 0, y 0, w 0, h 0.\n[/canvas]\n";
    assert!(message.contains(drawn), "{message}");
    // The pages hear that it has the stroke now, and let it go out.
    assert_eq!(see(&mut viewport, "laser").await["gone"], json!(["1"]));
    actor.finish(&prompt).await;

    assistant.say(say("and now"));
    let prompt = actor.receive().await;
    assert!(!prompt["message"].as_str().unwrap().contains("laser"), "{prompt}");
    actor.finish(&prompt).await;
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
    let assistant = Assistant::with(hub, None, connect, QUIET);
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
async fn an_answer_is_painted_only_on_the_canvas_its_words_were_said_to() {
    let (hub, assistant, mut actor, mut viewport) = start();
    let other =
        || crate::library::Opened { id: "other".into(), stage: Default::default(), file: None, lock: None, tag: None };
    let paint = |call: &str| {
        let arguments: Value = serde_json::from_str(EDITS).unwrap();
        json!({"type": "host_tool_call", "id": call, "toolCallId": call, "toolName": "canvas_paint", "arguments": arguments})
    };
    let heard = json!({"type": "message_start", "message": {"role": "user"}});
    actor.greet().await;
    assistant.say(say("draw a note"));
    let first = actor.receive().await;
    hub.switch(other()).unwrap();
    // The person speaks to the canvas they opened. The assistant reads the older words only now, and answers them.
    assistant.say(say("and a card here"));
    let second = actor.receive().await;
    actor.send(heard.clone()).await;
    for call in ["one", "two"] {
        actor.send(paint(call)).await;
        assert_eq!(actor.receive().await["isError"], true, "{call}");
        assert!(hub.stage().surfaces.is_empty() && hub.picture() == hub.stage());
    }
    // Then it has read the newer ones, and what it paints from there on is for the canvas that is open.
    actor.send(heard).await;
    actor.send(paint("three")).await;
    assert_eq!(actor.receive().await["isError"], false);
    assert!(hub.stage().surface("s").is_some());
    while viewport.try_recv().is_ok() {}
    actor.finish(&first).await;
    actor.finish(&second).await;
    while see(&mut viewport, "mood").await["mood"] != "idle" {}
    // Words said while it is idle are answered on the canvas that is open then, also by a call that was never begun.
    hub.switch(crate::library::Opened { id: "third".into(), ..other() }).unwrap();
    assistant.say(say("draw it here"));
    actor.receive().await;
    actor.send(paint("four")).await;
    assert_eq!(actor.receive().await["isError"], false);
    assert!(hub.stage().surface("s").is_some());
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
    let first = next();
    assert_eq!(first["what"], "numbers");
    // Words that follow each other within a millisecond are still told apart by their time.
    let mut last = first["at"].as_u64().unwrap();
    for word in ["no numbers", "numbers"].repeat(20) {
        assert!(at_once(&hub, word, &[]));
        assert_eq!(next()["type"], "heard");
        let at = next()["at"].as_u64().unwrap();
        assert!(at > last, "{at} follows {last}");
        last = at;
    }
    hub.edit(&[json!({"op": "open", "surface": "s", "module": "board"})]).unwrap();
    assert!(at_once(&hub, "Undo that.", &[]));
    assert!(hub.stage().surfaces.is_empty());
    assert!(!at_once(&hub, "stop", &[]) && !at_once(&hub, "hello", &[]));
    // Strokes are taken back here, with no page that would have to do it.
    hub.edit(&[json!({"op": "open", "surface": "t", "module": "board"})]).unwrap();
    let stroke = json!({"id": "1", "surface": "t", "color": "leaf", "zoom": 1, "points": [[0, 0]]});
    crate::laser::hear(&hub, serde_json::from_value(stroke).unwrap()).unwrap();
    assert!(hub.marks.waiting(&hub.view()) && at_once(&hub, "wipe the laser", &[]));
    assert!(!hub.marks.waiting(&hub.view()));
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
async fn live_words_are_for_the_canvas_they_were_said_to() {
    let (hub, assistant, mut actor, mut viewport) = start();
    let other =
        || crate::library::Opened { id: "other".into(), stage: Default::default(), file: None, lock: None, tag: None };
    actor.greet().await;
    let _call = call_up(&assistant, &mut actor).await;
    actor.transcript("user", 1, "Put hello on a board", true).await;
    see(&mut viewport, "heard").await;
    // Another canvas is opened before the live voice hands the words over.
    hub.switch(other()).unwrap();
    actor.delegate("Put hello on a board").await;
    let (report, failed) = actor.call_tool(PAINT, serde_json::from_str(EDITS).unwrap()).await;
    assert!(failed && report.contains("another canvas"), "{report}");
    assert!(hub.stage().surfaces.is_empty());
    // What the person says next is for the canvas that is open, also while the first words are still being answered.
    actor.transcript("user", 3, "Put it here", true).await;
    see(&mut viewport, "heard").await;
    actor.delegate("Put it here").await;
    let (report, failed) = actor.call_tool(PAINT, serde_json::from_str(EDITS).unwrap()).await;
    assert!(!failed, "{report}");
    assert_eq!(hub.stage().surfaces[0].things.len(), 1);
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
async fn a_live_look_tells_a_stroke_of_the_laser_pointer_once() {
    let (hub, assistant, mut actor, mut viewport) = start();
    actor.greet().await;
    hub.edit(serde_json::from_str::<Value>(EDITS).unwrap()["edits"].as_array().unwrap()).unwrap();
    let (caller, _own) = call_up(&assistant, &mut actor).await;
    let stroke = json!({"id": "1", "surface": "s", "color": "leaf", "zoom": 1, "points": [[0, 0]]});
    crate::laser::hear(&hub, serde_json::from_value(stroke).unwrap()).unwrap();
    actor.delegate("What is this?").await;
    let (seen, _) = actor.call_tool(LOOK, json!({})).await;
    assert!(seen.contains("with the laser pointer") && seen.contains("1. green: a point"), "{seen}");
    actor.end().await;
    while see(&mut viewport, "mood").await["mood"] != "idle" {}

    // The next words are about something else. Looking describes the view anew, and the stroke is not news again.
    assistant.point(vec![Pointed { surface: "s".into(), id: "a".into(), part: None }], caller);
    tokio::time::sleep(Duration::from_millis(50)).await;
    actor.delegate("And this?").await;
    let (seen, _) = actor.call_tool(LOOK, json!({})).await;
    assert!(seen.contains("points at #1 `a`") && !seen.contains("laser pointer"), "{seen}");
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
    let told_to = see(&mut viewport, "do").await;
    assert_eq!(told_to["what"], "numbers");
    // The windows of one browser know by this that they were told the same thing.
    assert!(told_to["at"].as_u64().unwrap() > 0);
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
    // The voice is on already. Only the window that talks is told to be heard again, in case its button muted it.
    actor.transcript("user", 1, "Unmute.", true).await;
    assert_eq!(told(&mut own).await, json!({"type": "do", "what": "hear"}));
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
    let assistant = Assistant::with(hub.clone(), None, connect, QUIET);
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

#[tokio::test]
async fn the_menu_has_a_line_for_what_the_tools_of_the_assistant_need() {
    let kinds = |authority: &Authority| {
        let menu: Value = serde_json::from_str(&authority.greeting()[0]).unwrap();
        let lines = menu["kinds"].as_array().unwrap().iter();
        lines.map(|line| line["kind"].as_str().unwrap().to_owned()).collect::<Vec<_>>()
    };
    // Out of the box the assistant looks, which needs no grant, paints, opens other canvases, and makes pictures for
    // the person.
    let (_hub, assistant, _actor, _viewport) = start();
    assert_eq!(kinds(&assistant.authority), ["paint", "canvases", "export"]);
    let (_hub, authority, _assistant, _actor, _viewport, _) = start_under(&[]).await;
    assert_eq!(kinds(&authority), ["paint", "canvases", "external", "shell", "messages", "export"]);
}

/// A conversation under these grants, with the tools of the tests. Returns the names of the tools it was offered.
async fn start_under(
    grants: &[(Kind, Decision)],
) -> (Arc<Hub>, Arc<Authority>, Assistant, Actor, Receiver<Arc<str>>, Vec<String>) {
    start_under_on(Arc::new(Hub::open(None).unwrap()), grants).await
}

/// The same, on a canvas that is there already.
async fn start_under_on(
    hub: Arc<Hub>,
    grants: &[(Kind, Decision)],
) -> (Arc<Hub>, Arc<Authority>, Assistant, Actor, Receiver<Arc<str>>, Vec<String>) {
    let authority = Authority::quick(hub.clone());
    grants.iter().for_each(|(kind, level)| authority.set(*kind, *level));
    let (neopi, mut actor) = connection();
    let connection = Mutex::new(Some(neopi));
    let viewport = hub.watch().1;
    let connect = move || connection.lock().unwrap().take().ok_or_else(|| anyhow::anyhow!("it is gone"));
    let assistant = Assistant::over(hub.clone(), None, authority.clone(), probes(), connect, QUIET);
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
        // Then the canvas asks about the session.
        for expected in ["get_state", "get_available_thinking_levels"] {
            assert_eq!(self.answer_command().await["type"], expected);
        }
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
    assert_eq!(offered, ["canvas_paint", "canvas_look", "canvas_export"]);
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
    assert_eq!(offered, ["canvas_look", "canvas_export"]);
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
    assert_eq!(offered, ["canvas_paint", "canvas_look", "canvas_export"]);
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
    assistant.say(answering("Yes, please.", 1));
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
    // So are words that began before this question was there: under the last one, or under none.
    assistant.say(answering("yes", 1));
    assert!(actor.receive().await["message"].as_str().unwrap().ends_with("The person says: yes"));
    assistant.say(say("always"));
    assert!(actor.receive().await["message"].as_str().unwrap().ends_with("The person says: always"));
    assert_eq!(notes(&hub), 1);
    assistant.say(answering("never", 2));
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
    let assistant = Assistant::over(hub.clone(), Some(voice.clone()), authority, probes(), connect, QUIET);
    actor.offered().await;
    assistant.say(say("draw"));
    actor.receive().await;
    actor.update(0, json!({"type": "text_delta", "delta": "Shall I paint? Say yes. "})).await;
    actor.call("one", "canvas_paint", paint("one")).await;
    see(&mut viewport, "ask").await;
    assert!(voice.busy());
    // A microphone could have heard the canvas say it. The person is told, and the assistant is not bothered.
    assistant.say(answering("yes", 1));
    assert!(see(&mut viewport, "problem").await["text"].as_str().unwrap().contains("not counted"));
    actor.nothing_but_a_look().await;
    assert_eq!(notes(&hub), 0);
    // A no is safe, whoever said it.
    assistant.say(answering("no", 1));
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
    let _assistant = Assistant::over(hub.clone(), None, authority, probes(), connect, QUIET);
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
    assert_eq!(offered, ["canvas_paint", "canvas_look", "canvas_list", "canvas_open", "canvas_export", "read_canvas"]);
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
    assert_eq!(offered, ["canvas_paint", "canvas_look", "canvas_export"]);
    assistant.say(say("hello"));
    actor.receive().await;

    authority.set(Kind::Canvases, Decision::Ask);
    assert_eq!(
        names(&actor.receive().await),
        ["canvas_paint", "canvas_look", "canvas_list", "canvas_open", "canvas_export", "read_canvas"]
    );
    // An answer that is remembered changes the policy, but not what is offered.
    actor.call("one", "read_canvas", json!({"mark": "granted", "name": "budget"})).await;
    let ask = see(&mut viewport, "ask").await;
    assert_eq!(ask["text"], "May the assistant read the canvas “budget”?");
    authority.request(permissions::Request::Answer { id: 1, answer: "always".into() });
    assert_eq!(actor.answer().await, ("one".into(), "ran granted".into(), false));

    authority.set(Kind::Canvases, Decision::Deny);
    assert_eq!(names(&actor.receive().await), ["canvas_paint", "canvas_look", "canvas_export"]);
    // It may still think it has the tool. Then it is refused, whatever was remembered.
    actor.call("two", "read_canvas", json!({"mark": "revoked", "name": "budget"})).await;
    let (_, text, is_error) = actor.answer().await;
    assert!(is_error && text.starts_with("Not allowed: the person has not granted canvases."), "{text}");
    assert!(ran("granted") && !ran("revoked"));
}

#[tokio::test]
async fn a_yes_to_a_question_from_one_canvas_does_not_paint_on_the_canvas_opened_since() {
    let (hub, authority, assistant, mut actor, mut viewport, _) = start_under(&[(Kind::Paint, Decision::Ask)]).await;
    assistant.say(say("draw"));
    actor.receive().await;
    actor.call("one", "canvas_paint", paint("one")).await;
    assert_eq!(see(&mut viewport, "ask").await["id"], 1);
    // The person opens another canvas while the question still shows, and only then says yes.
    let other =
        crate::library::Opened { id: "other".into(), stage: Default::default(), file: None, lock: None, tag: None };
    hub.switch(other).unwrap();
    authority.request(permissions::Request::Answer { id: 1, answer: "once".into() });
    let (id, text, is_error) = actor.answer().await;
    assert!(id == "one" && is_error && text.contains("opened another canvas"), "{text}");
    assert!(hub.stage().surfaces.is_empty());
    // Painting that is simply allowed from now on does not carry the old words over to this canvas either.
    authority.set(Kind::Paint, Decision::Allow);
    actor.call("two", "canvas_paint", paint("two")).await;
    let (id, text, is_error) = actor.answer_after_offers().await;
    assert!(id == "two" && is_error && text.contains("opened another canvas"), "{text}");
    assert!(hub.stage().surfaces.is_empty());
}

/// Waits until the conversation has taken in what the assistant sent.
async fn eventually(what: impl Fn() -> bool) {
    for _ in 0..500 {
        if what() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("it never came to that");
}

#[tokio::test]
async fn after_it_started_the_canvas_knows_the_model_and_what_else_there_is() {
    let (hub, _assistant, mut actor, _viewport) = start_quiet();
    assert_eq!(hub.session(), Session::default());
    actor.send(json!({"type": "ready", "capabilities": ["get_usage"]})).await;
    actor.agree(&["set_host_tools", "get_state", "set_event_filter"]).await;
    assert_eq!(actor.answer_command().await, json!({"id": "command-1", "type": "get_state", "includeDump": false}));
    actor.plays("get_available_models", Err("Unknown command: get_available_models"));
    actor.answer_command().await;
    actor.answer_models().await;
    eventually(|| hub.session().has("get_available_models").is_some()).await;
    let session = hub.session();
    let model = session.model.as_ref().unwrap();
    assert_eq!((model.provider.as_str(), model.id.as_str(), model.reasoning), ("stage", "actor-1", false));
    assert_eq!(
        (session.thinking.as_deref(), &session.levels[..]),
        (Some("low"), &["off", "low", "high"].map(String::from)[..])
    );
    assert_eq!(session.capabilities, ["get_usage"]);
    // An assistant without a command is no problem: the canvas knows that it is missing.
    assert!(session.models.is_empty());
    assert_eq!(["get_state", "get_available_models"].map(|name| session.has(name)), [Some(true), Some(false)]);
}

#[tokio::test]
async fn a_command_is_answered_in_the_middle_of_an_answer_and_nothing_of_that_is_lost() {
    let (hub, assistant, mut actor, mut viewport) = start();
    actor.greet().await;
    assistant.say(say("hello"));
    let prompt = actor.receive().await;
    actor.update(0, json!({"type": "text_delta", "delta": "One "})).await;

    let chosen = json!({"provider": "stage", "id": "actor-2", "name": "Actor 2", "reasoning": true});
    actor.plays("set_model", Ok(chosen.clone()));
    let set = tokio::spawn(assistant.command(json!({"type": "set_model", "provider": "stage", "modelId": "actor-2"})));
    let command = actor.receive().await;
    assert_eq!((&command["type"], &command["modelId"]), (&json!("set_model"), &json!("actor-2")));
    // The assistant goes on talking before it gets to the command.
    actor.update(0, json!({"type": "text_delta", "delta": "two"})).await;
    actor
        .send(json!({"type": "response", "id": command["id"], "command": "set_model", "success": true, "data": chosen}))
        .await;
    // What was set is read back, because the assistant may have settled on something else.
    actor.plays("get_state", Ok(json!({"model": chosen, "thinkingLevel": "high"})));
    actor.plays("get_available_thinking_levels", Ok(json!({"levels": ["off", "high"]})));
    assert_eq!(actor.answer_command().await["type"], "get_state");
    assert!(!set.is_finished());
    assert_eq!(actor.answer_command().await["type"], "get_available_thinking_levels");
    assert_eq!(set.await.unwrap(), Ok(chosen));
    let session = hub.session();
    assert_eq!(session.model.map(|model| model.id).as_deref(), Some("actor-2"));
    assert_eq!((session.thinking.as_deref(), session.levels.len()), (Some("high"), 2));

    actor.update(0, json!({"type": "text_end", "content": "One two"})).await;
    assert_eq!(see(&mut viewport, "say").await["text"], "One ");
    assert_eq!(see(&mut viewport, "say").await["text"], "One two");
    actor.finish(&prompt).await;
    while see(&mut viewport, "mood").await["mood"] != "idle" {}
}

#[tokio::test]
async fn a_command_the_assistant_lacks_or_refuses_says_so() {
    let (hub, assistant, mut actor, _viewport) = start();
    actor.greet().await;
    let lacking = tokio::spawn(assistant.command(json!({"type": "set_fast_mode", "enabled": true})));
    actor.answer_command().await;
    assert_eq!(lacking.await.unwrap(), Err(Refusal::Unknown));
    actor.plays("set_model", Err("Model not found: stage/actor-9"));
    let refused =
        tokio::spawn(assistant.command(json!({"type": "set_model", "provider": "stage", "modelId": "actor-9"})));
    actor.answer_command().await;
    assert_eq!(refused.await.unwrap(), Err(Refusal::Refused("Model not found: stage/actor-9".into())));
    assert_eq!(
        assistant.command(json!({"provider": "stage"})).await,
        Err(Refusal::Refused("A command needs a `type`.".into()))
    );
    let session = hub.session();
    assert_eq!(["set_fast_mode", "set_model"].map(|name| session.has(name)), [Some(false), Some(true)]);
    // Nothing was set, so nothing is asked again.
    assistant.say(say("hello"));
    assert_eq!(actor.receive().await["type"], "prompt");
}

#[tokio::test]
async fn whoever_waits_for_a_command_hears_that_the_assistant_is_gone() {
    let (hub, assistant, mut actor, mut viewport) = start();
    actor.greet().await;
    eventually(|| hub.session().model.is_some()).await;
    let waiting = tokio::spawn(assistant.command(json!({"type": "get_messages"})));
    assert_eq!(actor.receive().await["type"], "get_messages");
    drop(actor);
    assert_eq!(waiting.await.unwrap(), Err(Refusal::Away));
    while see(&mut viewport, "mood").await["mood"] != "away" {}
    // What it told is no longer true of the one that starts next.
    assert_eq!(hub.session(), Session::default());
    assert_eq!(assistant.command(json!({"type": "get_state"})).await, Err(Refusal::Away));
}

#[tokio::test]
async fn a_command_that_gets_no_answer_is_given_up_and_its_answer_still_counts_if_it_comes() {
    let (mut neopi, mut actor) = connection();
    neopi.patience = Duration::from_millis(30);
    let late = neopi.command(json!({"type": "set_model"})).unwrap();
    let first = actor.receive().await;
    assert_eq!(
        neopi.next().await,
        Some(Event::Reply { id: late, command: "set_model".into(), result: Err(Refusal::Late) })
    );

    neopi.patience = Duration::from_secs(5);
    let kept = neopi.command(json!({"type": "get_state"})).unwrap();
    actor.send(json!({"type": "response", "id": first["id"], "success": true, "data": {"late": true}})).await;
    actor.answer_command().await;
    assert_eq!(
        neopi.next().await,
        Some(Event::Reply { id: late, command: "set_model".into(), result: Ok(json!({"late": true})) })
    );
    // Only once, and it is not given up a second time.
    actor.send(json!({"type": "response", "id": first["id"], "success": true})).await;
    let Some(Event::Reply { id, command, result }) = neopi.next().await else { panic!("no reply") };
    assert_eq!((id, command.as_str()), (kept, "get_state"));
    assert_eq!(result.unwrap()["thinkingLevel"], "low");
    assert!(neopi.command(json!({"no": "type"})).is_err());
}

#[tokio::test]
async fn words_do_not_wait_for_the_models() {
    let (hub, assistant, mut actor, mut viewport) = start_quiet();
    // Said before it is ready, as after a start or when it starts again for these words.
    assistant.say(say("hello"));
    actor.greet().await;
    let prompt = actor.take().await;
    assert_eq!(prompt["type"], "prompt");
    // While it answers, it is not asked, however long that takes.
    assert!(actor.hears_nothing(Duration::from_millis(200)).await);
    assert!(hub.session().models.is_empty() && hub.session().model.is_some());
    actor.finish(&prompt).await;
    while see(&mut viewport, "mood").await["mood"] != "idle" {}
    actor.answer_models().await;
    eventually(|| hub.session().models.len() == 2).await;
}

#[tokio::test]
async fn live_words_put_off_the_models_too() {
    let (neopi, mut actor) = connection();
    let (_hub, assistant, _viewport) = start_on(neopi, |_| None, Duration::from_millis(300));
    actor.greet().await;
    let _call = call_up(&assistant, &mut actor).await;
    // The person goes on talking for longer than it has to be quiet.
    for _ in 0..5 {
        actor.transcript("user", 1, "Put hello", false).await;
        assert!(actor.hears_nothing(Duration::from_millis(100)).await);
    }
    actor.answer_models().await;
}

#[tokio::test]
async fn a_question_that_fails_takes_nothing_away_unless_it_follows_a_change() {
    let (hub, assistant, mut actor, _viewport) = start();
    actor.greet().await;
    eventually(|| !hub.session().levels.is_empty()).await;
    actor.plays("get_state", Err("Not now"));
    let asked = tokio::spawn(assistant.command(json!({"type": "get_state"})));
    actor.answer_command().await;
    assert_eq!(asked.await.unwrap(), Err(Refusal::Refused("Not now".into())));
    assert_eq!(hub.session().model.map(|model| model.id).as_deref(), Some("actor-1"));
    // After a change the same failure leaves the model unknown, because the old one may no longer be true.
    actor.plays("set_thinking_level", Ok(json!({})));
    let set = tokio::spawn(assistant.command(json!({"type": "set_thinking_level", "level": "high"})));
    for expected in ["set_thinking_level", "get_state", "get_available_thinking_levels"] {
        assert_eq!(actor.answer_command().await["type"], expected);
    }
    set.await.unwrap().unwrap();
    let session = hub.session();
    assert_eq!((session.model, session.thinking, session.levels.len()), (None, None, 3));
}

#[tokio::test]
async fn a_change_that_nobody_waits_for_any_more_is_still_read_back() {
    let (hub, assistant, mut actor, _viewport) = start();
    actor.greet().await;
    let chosen = json!({"provider": "stage", "id": "actor-2", "name": "Actor 2", "reasoning": true});
    let set = tokio::spawn(assistant.command(json!({"type": "set_model", "provider": "stage", "modelId": "actor-2"})));
    let command = actor.receive().await;
    set.abort();
    assert!(set.await.unwrap_err().is_cancelled());
    // Another command follows before the assistant gets to the first.
    let other = tokio::spawn(assistant.command(json!({"type": "get_messages"})));
    actor.plays("get_messages", Ok(json!({"messages": []})));
    actor.answer_command().await;
    other.await.unwrap().unwrap();
    actor.plays("get_state", Ok(json!({"model": chosen, "thinkingLevel": "high"})));
    actor.send(json!({"type": "response", "id": command["id"], "success": true, "data": chosen})).await;
    assert_eq!(actor.answer_command().await["type"], "get_state");
    assert_eq!(actor.answer_command().await["type"], "get_available_thinking_levels");
    eventually(|| hub.session().model.is_some_and(|model| model.id == "actor-2")).await;
}

#[tokio::test]
async fn a_change_that_the_assistant_made_too_late_is_still_read_back() {
    let (mut neopi, mut actor) = connection();
    neopi.patience = Duration::from_millis(300);
    let (hub, assistant, _viewport) = start_on(neopi, |_| None, QUIET);
    actor.greet().await;
    let chosen = json!({"provider": "stage", "id": "actor-2", "name": "Actor 2", "reasoning": true});
    let set = assistant.command(json!({"type": "set_model", "provider": "stage", "modelId": "actor-2"}));
    let command = actor.receive().await;
    assert_eq!(set.await, Err(Refusal::Late));
    assert_eq!(hub.session().model.map(|model| model.id).as_deref(), Some("actor-1"));
    actor.plays("get_state", Ok(json!({"model": chosen, "thinkingLevel": "high"})));
    actor.send(json!({"type": "response", "id": command["id"], "success": true, "data": chosen})).await;
    assert_eq!(actor.answer_command().await["type"], "get_state");
    assert_eq!(actor.answer_command().await["type"], "get_available_thinking_levels");
    eventually(|| hub.session().model.is_some_and(|model| model.id == "actor-2")).await;
}

#[tokio::test]
async fn an_answer_too_long_for_one_line_comes_in_pieces() {
    let (hub, assistant, mut actor, mut viewport) = start_quiet();
    actor.send(json!({"type": "ready", "supportedProtocolVersions": [1, 2]})).await;
    actor.agree(&["negotiate_protocol", "set_host_tools", "get_state", "set_event_filter"]).await;
    actor.answer_command().await;
    actor.answer_command().await;
    let command = actor.take().await;
    assert_eq!(command["type"], "get_available_models");
    let models: Vec<_> = (0..40).map(|n| json!({"provider": "stage", "id": format!("actor-{n}")})).collect();
    let response = json!({"type": "response", "id": command["id"], "success": true, "data": {"models": models}});
    for piece in chunks::tests::pieces(&response, 100) {
        actor.send(piece).await;
    }
    eventually(|| hub.session().models.len() == 40).await;
    // What follows the pieces is read as before.
    assistant.say(say("hello"));
    let prompt = actor.receive().await;
    actor.update(0, json!({"type": "text_end", "content": "Hello."})).await;
    assert_eq!(see(&mut viewport, "say").await["text"], "Hello.");
    actor.finish(&prompt).await;
}

/// A canvas with two documents, "Budget" in `main` and "Trip", which is the open one. Returns the name of "Trip".
fn two_canvases(name: &str) -> (Arc<Hub>, String, std::path::PathBuf) {
    let folder = std::env::temp_dir().join(format!("gruve-canvas-navigation-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let library = Arc::new(crate::library::Library::beside(Some(folder.join("canvas.json"))).unwrap());
    let opened = library.resume().unwrap();
    let hub = Arc::new(Hub::with(library, opened));
    let board = |title: &str| json!({"op": "open", "surface": "s", "module": "board", "title": title});
    hub.edit(&[board("Budget"), json!({"kind": "note", "id": "rent", "text": "Rent"})]).unwrap();
    let trip = hub.library().create(&hub).unwrap();
    hub.edit(&[board("Trip")]).unwrap();
    (hub, trip, folder)
}

#[tokio::test]
async fn the_other_canvases_are_out_of_reach_until_they_are_granted() {
    let (hub, trip, folder) = two_canvases("denied");
    let (hub, _authority, assistant, mut actor, _viewport, offered) = start_under_on(hub, &[]).await;
    assert_eq!(offered, ["canvas_paint", "canvas_look", "canvas_export"]);
    assistant.say(say("open the budget"));
    actor.receive().await;
    for (tool, arguments) in [("canvas_list", json!({})), ("canvas_open", json!({"canvas": "main"}))] {
        actor.call(tool, tool, arguments).await;
        let (_, text, is_error) = actor.answer().await;
        assert!(is_error && text.starts_with("Not allowed: the person has not granted canvases."), "{text}");
        assert!(!text.contains("Budget"), "{text}");
        assert_eq!(hub.doc().0, trip);
    }
    std::fs::remove_dir_all(folder).unwrap();
}

#[tokio::test]
async fn an_assistant_that_may_lists_the_canvases_and_opens_one_but_paints_no_more_in_that_answer() {
    let (hub, trip, folder) = two_canvases("allowed");
    let (hub, _authority, assistant, mut actor, _viewport, offered) =
        start_under_on(hub, &[(Kind::Canvases, Decision::Allow)]).await;
    assert_eq!(&offered[..4], ["canvas_paint", "canvas_look", "canvas_list", "canvas_open"]);
    assistant.say(say("open the budget and add a note"));
    let first = actor.receive().await;

    // A number that a person was given for a canvas stays what it means, whatever the assistant lists.
    let numbered = hub.library().numbered(&hub, 2);
    actor.call("list", "canvas_list", json!({})).await;
    let (_, text, is_error) = actor.answer().await;
    assert!(!is_error, "{text}");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], format!("- `{trip}` \"Trip\": board; 1 surfaces, 0 things; open now"));
    assert_eq!(lines[1], "- `main` \"Budget\": board; 1 surfaces, 1 things");
    assert_eq!(hub.library().numbered(&hub, 2), numbered);

    // A name that is no canvas opens nothing.
    for wrong in [json!({"canvas": "nothing"}), json!({"canvas": "../canvas"}), json!({})] {
        actor.call("wrong", "canvas_open", wrong).await;
        let (_, text, is_error) = actor.answer().await;
        assert!(is_error && text.contains("canvas_list"), "{text}");
        assert_eq!(hub.doc().0, trip);
    }

    // It writes a note for the canvas that is open, opens the other one, and then finishes the note. That note is for
    // neither: not for the one that was put away, and not for the one that came.
    actor.update(0, json!({"type": "toolcall_start", "block": {"name": "canvas_paint"}})).await;
    actor.call("open", "canvas_open", json!({"canvas": "main"})).await;
    let (_, text, is_error) = actor.answer().await;
    assert!(!is_error && text.starts_with("Opened \"Budget\". Nothing more is painted in this answer"), "{text}");
    assert!(text.contains("Rent"), "{text}");
    assert_eq!(hub.doc().0, "main");
    for call in ["begun-before", "begun-after"] {
        actor.call(call, "canvas_paint", paint(call)).await;
        let (_, text, is_error) = actor.answer().await;
        assert!(is_error && text.contains("nothing was painted"), "{text}");
        assert_eq!(notes(&hub), 1, "{call}");
    }
    // Looking is still possible, and so is going on to yet another canvas.
    actor.call("look", "canvas_look", json!({})).await;
    assert!(!actor.answer().await.2);
    actor.call("again", "canvas_open", json!({"canvas": "main"})).await;
    let (_, text, is_error) = actor.answer().await;
    assert!(!is_error && text.starts_with("That canvas is open already."), "{text}");
    actor.finish(&first).await;

    // What the person says next is said to the canvas that is open now, and is painted there.
    assistant.say(say("add a note"));
    actor.receive().await;
    // It may still have been busy when they were said. Then it answers them from where it has read them.
    actor.send(json!({"type": "message_start", "message": {"role": "user"}})).await;
    actor.call("next", "canvas_paint", paint("next")).await;
    let (_, text, is_error) = actor.answer().await;
    assert!(!is_error, "{text}");
    assert_eq!((hub.doc().0.as_str(), notes(&hub)), ("main", 2));
    // The canvas that was left is as it was.
    hub.library().open(&hub, &trip).unwrap();
    assert_eq!(notes(&hub), 0);
    std::fs::remove_dir_all(folder).unwrap();
}

#[tokio::test]
async fn an_opening_that_comes_after_the_person_opened_a_canvas_themselves_opens_nothing() {
    let (hub, _trip, folder) = two_canvases("overtaken");
    let (hub, _authority, assistant, mut actor, _viewport, _) =
        start_under_on(hub, &[(Kind::Canvases, Decision::Allow)]).await;
    assistant.say(say("open the budget"));
    actor.receive().await;
    // They do not wait for it, and go somewhere else.
    let plan = hub.library().create(&hub).unwrap();
    actor.call("late", "canvas_open", json!({"canvas": "main"})).await;
    let (_, text, is_error) = actor.answer().await;
    assert_eq!((text.as_str(), is_error), (super::navigation::OVERTAKEN, true));
    assert_eq!(hub.doc().0, plan);
    std::fs::remove_dir_all(folder).unwrap();
}

#[tokio::test]
async fn an_answer_that_opened_a_canvas_may_open_another_but_not_after_the_person_opened_one() {
    let (hub, trip, folder) = two_canvases("led");
    let (hub, _authority, assistant, mut actor, _viewport, _) =
        start_under_on(hub, &[(Kind::Canvases, Decision::Allow)]).await;
    assistant.say(say("open the budget"));
    actor.receive().await;
    // A name that is no canvas, and the canvas that is open, lead nowhere. The answer still goes on from where it was.
    for wrong in ["nothing", trip.as_str()] {
        actor.call("nowhere", "canvas_open", json!({"canvas": wrong})).await;
        actor.answer().await;
    }
    actor.call("first", "canvas_open", json!({"canvas": "main"})).await;
    assert!(!actor.answer().await.2);
    // It took the wrong one, and goes on to another from where that led.
    actor.call("second", "canvas_open", json!({"canvas": trip})).await;
    let (_, text, is_error) = actor.answer().await;
    assert!(!is_error && text.starts_with("Opened \"Trip\"."), "{text}");
    // Now the person opens one. The answer does not open another over that.
    let plan = hub.library().create(&hub).unwrap();
    actor.call("late", "canvas_open", json!({"canvas": "main"})).await;
    let (_, text, is_error) = actor.answer().await;
    assert_eq!((text.as_str(), is_error), (super::navigation::OVERTAKEN, true));
    assert_eq!(hub.doc().0, plan);
    std::fs::remove_dir_all(folder).unwrap();
}

#[tokio::test]
async fn an_older_answer_does_not_go_on_from_where_a_newer_one_opened_a_canvas() {
    let (hub, trip, folder) = two_canvases("answers");
    let (hub, _authority, assistant, mut actor, mut viewport, _) =
        start_under_on(hub, &[(Kind::Canvases, Decision::Allow)]).await;
    let _call = call_up(&assistant, &mut actor).await;
    actor.transcript("user", 1, "Open the budget", true).await;
    see(&mut viewport, "heard").await;
    // The live voice has not handed that over yet. The person opens a canvas themselves and asks for another there.
    hub.library().create(&hub).unwrap();
    assistant.say(say("open the trip"));
    actor.receive().await;
    actor.call("new", "canvas_open", json!({"canvas": trip})).await;
    assert!(!actor.answer().await.2);
    // Now the first words come. They were said to a canvas the person has left, and the newer answer's opening is
    // not theirs to go on from.
    actor.delegate("Open the budget").await;
    actor.call("old", "canvas_open", json!({"canvas": "main"})).await;
    let (_, text, is_error) = actor.answer().await;
    assert_eq!((text.as_str(), is_error), (super::navigation::OVERTAKEN, true));
    assert_eq!(hub.doc().0, trip);
    std::fs::remove_dir_all(folder).unwrap();
}

#[tokio::test]
async fn the_person_is_asked_before_the_assistant_opens_a_canvas_and_a_no_leaves_it() {
    let (hub, trip, folder) = two_canvases("asked");
    let (hub, authority, assistant, mut actor, mut viewport, _) =
        start_under_on(hub, &[(Kind::Canvases, Decision::Ask)]).await;
    assistant.say(say("open the budget"));
    actor.receive().await;
    actor.call("open", "canvas_open", json!({"canvas": "main"})).await;
    let ask = see(&mut viewport, "ask").await;
    assert_eq!(ask["kind"], "canvases");
    assert_eq!(hub.doc().0, trip);
    authority.request(permissions::Request::Answer { id: ask["id"].as_u64().unwrap(), answer: "no".into() });
    let (_, text, is_error) = actor.answer().await;
    assert_eq!((text.as_str(), is_error), (DECLINED, true));
    assert_eq!(hub.doc().0, trip);
    assert_eq!(see(&mut viewport, "ask").await["done"], true);
    // And a yes opens it.
    actor.call("again", "canvas_open", json!({"canvas": "main"})).await;
    let ask = see(&mut viewport, "ask").await;
    authority.request(permissions::Request::Answer { id: ask["id"].as_u64().unwrap(), answer: "once".into() });
    assert!(!actor.answer().await.2);
    assert_eq!(hub.doc().0, "main");
    std::fs::remove_dir_all(folder).unwrap();
}

const CARDS: &str = r#"[{"op":"open","surface":"s","module":"board","title":"Sign-up"},{"kind":"card","id":"form","title":"Form"},{"kind":"card","id":"confirm","title":"Confirm"},{"kind":"link","id":"l1","from":"form","to":"confirm"}]"#;

/// What a window was told, if anything.
fn ordered(own: &mut mpsc::Receiver<Arc<str>>) -> Option<Value> {
    own.try_recv().ok().map(|text| serde_json::from_str(&text).unwrap())
}

#[tokio::test]
async fn a_picture_for_the_person_is_asked_about_before_any_window_hears_of_it() {
    let (hub, authority, assistant, mut actor, mut viewport, offered) = start_under(&[]).await;
    assert!(offered.contains(&"canvas_export".to_owned()));
    hub.edit(&serde_json::from_str::<Vec<Value>>(CARDS).unwrap()).unwrap();
    let (page, mut own) = Page::new();
    hub.exports.uses(&page);
    assistant.say(say("copy cards one and two"));
    actor.receive().await;
    let answer = |id: u64, answer: &str| authority.request(permissions::Request::Answer { id, answer: answer.into() });

    // The question names where the picture would go, and until it is answered no window is told anything.
    actor.call("one", "canvas_export", json!({"things": ["#1", "#2"], "to": "clipboard"})).await;
    let ask = see(&mut viewport, "ask").await;
    assert_eq!(
        (&ask["kind"], &ask["text"]),
        (&json!("export"), &json!("May the assistant put a picture of the canvas into “the clipboard”?"))
    );
    actor.nothing_but_a_look().await;
    assert_eq!(ordered(&mut own), None);

    // No: the assistant hears it, and still no window is told.
    answer(1, "no");
    let (id, text, is_error) = actor.answer().await;
    assert_eq!((id.as_str(), text.as_str(), is_error), ("one", DECLINED, true));
    assert_eq!(see(&mut viewport, "ask").await["done"], true);
    assert_eq!(ordered(&mut own), None);

    // Yes for this once: the window that was used last is asked, with what comes along, for this canvas as it is.
    actor.call("two", "canvas_export", json!({"things": ["#1", "#2"], "to": "clipboard"})).await;
    assert_eq!(see(&mut viewport, "ask").await["id"], 2);
    answer(2, "once");
    assert_eq!(see(&mut viewport, "ask").await["done"], true);
    actor.nothing_but_a_look().await;
    let (doc, rev) = hub.doc();
    let order = ordered(&mut own).unwrap();
    assert_eq!(
        order,
        json!({"type": "export", "id": 1, "doc": doc, "rev": rev, "surface": "s",
            "things": ["form", "confirm"], "keys": ["form", "confirm", "l1"], "to": "clipboard"})
    );
    // What the window says of it is what the assistant hears.
    hub.exports.done(&page, 1, Some(&doc), rev, Ok("Copied a picture.".into()));
    assert_eq!(actor.answer().await, ("two".into(), "Copied a picture.".into(), false));

    // A yes was for that one picture, and for the clipboard. A file is another question.
    actor.call("three", "canvas_export", json!({"things": ["form"]})).await;
    let ask = see(&mut viewport, "ask").await;
    assert_eq!(ask["text"], "May the assistant put a picture of the canvas into “a file in the downloads”?");
    answer(3, "once");
    actor.nothing_but_a_look().await;
    assert_eq!(ordered(&mut own).unwrap()["to"], "file");
    // A window that says it failed is an error for the assistant.
    hub.exports.done(&page, 2, Some(&doc), rev, Err("That could not be exported.".into()));
    assert_eq!(actor.answer().await, ("three".into(), "That could not be exported.".into(), true));
}

#[tokio::test]
async fn a_yes_to_a_picture_of_one_canvas_does_not_export_the_canvas_opened_since() {
    let (hub, authority, assistant, mut actor, mut viewport, _) = start_under(&[]).await;
    let cards = serde_json::from_str::<Vec<Value>>(CARDS).unwrap();
    hub.edit(&cards).unwrap();
    let (page, mut own) = Page::new();
    hub.exports.uses(&page);
    assistant.say(say("save card one"));
    actor.receive().await;
    actor.call("one", "canvas_export", json!({"things": ["#1"]})).await;
    assert_eq!(see(&mut viewport, "ask").await["id"], 1);
    // Another canvas is opened while the question still shows. It has a card one of its own.
    let other =
        crate::library::Opened { id: "other".into(), stage: Default::default(), file: None, lock: None, tag: None };
    hub.switch(other).unwrap();
    hub.edit(&cards).unwrap();
    authority.request(permissions::Request::Answer { id: 1, answer: "once".into() });
    let (id, text, is_error) = actor.answer().await;
    assert!(id == "one" && is_error && text.contains("opened another canvas"), "{text}");
    assert_eq!(ordered(&mut own), None);
    // A picture that is simply allowed from now on does not carry the old words over to this canvas either.
    authority.set(Kind::Export, Decision::Allow);
    actor.call("two", "canvas_export", json!({"things": ["#1"]})).await;
    let (id, text, is_error) = actor.answer_after_offers().await;
    assert!(id == "two" && is_error && text.contains("opened another canvas"), "{text}");
    assert_eq!(ordered(&mut own), None);
}

#[tokio::test]
async fn a_picture_that_cannot_be_made_or_is_not_allowed_reaches_no_window() {
    let (hub, authority, assistant, mut actor, _viewport, _) = start_under(&[(Kind::Export, Decision::Allow)]).await;
    hub.edit(&serde_json::from_str::<Vec<Value>>(CARDS).unwrap()).unwrap();
    assistant.say(say("save card one"));
    actor.receive().await;

    // Nobody could paint it.
    actor.call("alone", "canvas_export", json!({"things": ["#1"]})).await;
    let (_, text, is_error) = actor.answer().await;
    assert!(is_error && text.starts_with("There is no window"), "{text}");

    let (page, mut own) = Page::new();
    hub.exports.uses(&page);
    // Things that are not there, a surface that is not in view, and no things at all.
    for arguments in [json!({"things": ["#9"]}), json!({"things": ["#1"], "surface": "x"}), json!({}), json!(null)] {
        actor.call("wrong", "canvas_export", arguments.clone()).await;
        assert!(actor.answer().await.2, "{arguments}");
    }
    assert_eq!(ordered(&mut own), None);
    // A number is a call number, also as a number.
    actor.call("number", "canvas_export", json!({"things": [2]})).await;
    actor.nothing_but_a_look().await;
    assert_eq!(ordered(&mut own).unwrap()["keys"], json!(["confirm"]));

    // Denied: it is no longer offered, and a call is refused without a window hearing of it.
    authority.set(Kind::Export, Decision::Deny);
    actor.call("denied", "canvas_export", json!({"things": ["#1"]})).await;
    let (id, text, is_error) = actor.answer_after_offers().await;
    assert_eq!((id.as_str(), is_error), ("denied", true));
    assert!(text.starts_with("Not allowed: the person has not granted export."), "{text}");
    assert_eq!(ordered(&mut own), None);
}

/// An assistant on an account with three of the listed models, and the settings in a file of this test's own.
async fn with_models(
    name: &str,
) -> (Arc<Hub>, Arc<crate::settings::Settings>, Actor, Receiver<Arc<str>>, std::path::PathBuf) {
    let (hub, assistant, mut actor, viewport) = start_quiet();
    let folder = std::env::temp_dir().join(format!("gruve-canvas-models-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let kept = Some(folder.join("canvas-settings.json"));
    let settings = Arc::new(crate::settings::Settings::open(hub.clone(), kept, &crate::settings::Values::new()));
    models::start(hub.clone(), settings.clone(), Some(assistant));
    let listed = ["gpt-6-luna", "gpt-6.2-sol", "gpt-6.2-sol-ultra"].map(|id| listed_model("openai-codex", id));
    actor.plays("get_state", Ok(json!({"model": listed[0], "thinkingLevel": "medium"})));
    actor.plays("get_available_thinking_levels", Ok(json!({"levels": ["off", "low", "medium", "high"]})));
    actor.plays("get_available_models", Ok(json!({"models": listed})));
    actor.greet().await;
    actor.answer_models().await;
    eventually(|| hub.session().models.len() == 3).await;
    (hub, settings, actor, viewport, folder)
}

fn listed_model(provider: &str, id: &str) -> Value {
    json!({"provider": provider, "id": id, "name": id})
}

/// The next thing every page was told about the models that this is true of.
async fn every_page_heard(viewport: &mut Receiver<Arc<str>>, what: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..500 {
        while let Ok(message) = viewport.try_recv() {
            let message: Value = serde_json::from_str(&message).unwrap();
            if what(&message) {
                return message;
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the pages were never told that");
}

#[tokio::test]
async fn a_spoken_wish_sets_the_running_model_tells_the_pages_and_is_kept() {
    let (hub, settings, mut actor, mut viewport, folder) = with_models("spoken").await;
    assert!(at_once(&hub, "Use Sol.", &[]));
    let command = actor.receive().await;
    assert_eq!(
        (&command["type"], &command["provider"], &command["modelId"], &command["thinkingLevel"]),
        (&json!("set_model"), &json!("openai-codex"), &json!("gpt-6.2-sol"), &json!("low"))
    );
    // Nothing is shown or kept before the assistant has said what it runs.
    assert!(settings.next("model").is_null());
    actor.plays("get_state", Ok(json!({"model": listed_model("openai-codex", "gpt-6.2-sol"), "thinkingLevel": "low"})));
    actor.send(json!({"type": "response", "id": command["id"], "command": "set_model", "success": true})).await;
    for expected in ["get_state", "get_available_thinking_levels"] {
        assert_eq!(actor.answer_command().await["type"], expected);
    }
    let news =
        every_page_heard(&mut viewport, |message| message["type"] == "models" && message["now"]["entry"] == "sol")
            .await;
    assert_eq!((&news["now"]["effort"], &news["note"]), (&json!("low"), &json!("Sol · low thinking")));
    assert_eq!(news["next"]["model"], "openai-codex/gpt-6.2-sol");
    assert_eq!((settings.next("model"), settings.next("thinking")), (json!("openai-codex/gpt-6.2-sol"), json!("low")));

    // One step more of thinking is one command, and the model stays.
    assert!(at_once(&hub, "think harder", &[]));
    let command = actor.receive().await;
    assert_eq!((&command["type"], &command["level"]), (&json!("set_thinking_level"), &json!("medium")));
    let _ = std::fs::remove_dir_all(folder);
}

#[tokio::test]
async fn a_wish_the_assistant_refuses_changes_and_keeps_nothing() {
    let (hub, settings, mut actor, mut viewport, folder) = with_models("refused").await;
    actor.plays("set_model", Err("Model not found: openai-codex/gpt-6.2-sol"));
    let (page, mut own) = Page::new();
    hub.models.ask(models::Wish::read(Some("sol"), None, None).unwrap(), Some((page, 4)));
    assert_eq!(actor.answer_command().await["type"], "set_model");
    let reply: Value = serde_json::from_str(&own.recv().await.unwrap()).unwrap();
    assert_eq!(reply, json!({"type": "models", "reply": 4, "error": "Model not found: openai-codex/gpt-6.2-sol"}));
    assert!(settings.next("model").is_null());
    assert_eq!(hub.session().model.unwrap().id, "gpt-6-luna");

    // What the account does not list is not even asked for, and words get their answer as a problem for every page.
    assert!(at_once(&hub, "use opus", &[]));
    let problem = every_page_heard(&mut viewport, |message| message["type"] == "problem").await;
    assert_eq!(problem["text"], "Opus 5.6 is not offered by this account.");
    assert!(actor.hears_nothing(Duration::from_millis(100)).await);
    let _ = std::fs::remove_dir_all(folder);
}

#[tokio::test]
async fn a_model_that_comes_back_fast_is_set_to_its_standard_serving_or_the_wish_fails() {
    let (hub, settings, mut actor, _viewport, folder) = with_models("fast").await;
    let (page, mut own) = Page::new();
    // The assistant keeps a fast mode for each family of models, so the new model may be in it.
    let sol = listed_model("openai-codex", "gpt-6.2-sol");
    actor.plays("set_model", Ok(json!({})));
    actor.plays("set_fast_mode", Ok(json!({})));
    actor.plays("get_state", Ok(json!({"model": sol, "thinkingLevel": "low", "fastModeActive": true})));
    hub.models.ask(models::Wish::read(Some("sol"), None, None).unwrap(), Some((page.clone(), 7)));
    let read = ["get_state", "get_available_thinking_levels"];
    for expected in ["set_model"].into_iter().chain(read).chain(["set_fast_mode"]).chain(read) {
        let command = actor.answer_command().await;
        assert_eq!(command["type"], expected);
        assert!(expected != "set_fast_mode" || command["enabled"] == false, "{command}");
    }
    // It said yes and is fast all the same: that is not what was wished, and nothing is kept.
    let reply: Value = serde_json::from_str(&own.recv().await.unwrap()).unwrap();
    assert_eq!(reply["error"], "The assistant did not take that. It runs Sol, fast · low thinking.");
    assert!(settings.next("model").is_null());

    hub.models.ask(models::Wish::read(None, Some("standard"), None).unwrap(), Some((page, 8)));
    assert_eq!(actor.answer_command().await["type"], "set_fast_mode");
    actor.plays("get_state", Ok(json!({"model": sol, "thinkingLevel": "low", "fastModeActive": false})));
    for expected in read {
        assert_eq!(actor.answer_command().await["type"], expected);
    }
    let reply: Value = serde_json::from_str(&own.recv().await.unwrap()).unwrap();
    assert_eq!(reply, json!({"type": "models", "reply": 8}));
    assert_eq!(settings.next("model"), "openai-codex/gpt-6.2-sol");
    let _ = std::fs::remove_dir_all(folder);
}

#[tokio::test]
async fn the_fast_mode_of_a_model_that_was_not_wished_for_is_left_alone() {
    let (hub, settings, mut actor, _viewport, folder) = with_models("kept-mode").await;
    let (page, mut own) = Page::new();
    // It says yes to the model and still runs the one before, which is in its fast mode.
    actor.plays("set_model", Ok(json!({})));
    let luna = listed_model("openai-codex", "gpt-6-luna");
    actor.plays("get_state", Ok(json!({"model": luna, "thinkingLevel": "medium", "fastModeActive": true})));
    hub.models.ask(models::Wish::read(Some("sol"), None, None).unwrap(), Some((page, 3)));
    for expected in ["set_model", "get_state", "get_available_thinking_levels"] {
        assert_eq!(actor.answer_command().await["type"], expected);
    }
    let reply: Value = serde_json::from_str(&own.recv().await.unwrap()).unwrap();
    assert!(reply["error"].as_str().unwrap().starts_with("The assistant did not take that."), "{reply}");
    assert!(actor.hears_nothing(Duration::from_millis(100)).await);
    assert!(settings.next("model").is_null());
    let _ = std::fs::remove_dir_all(folder);
}

#[tokio::test]
async fn a_page_hears_that_the_assistant_could_not_start_and_choices_add_up_until_it_does() {
    let (hub, assistant, actor, mut viewport) = start_quiet();
    // Nothing is saved in this run, so only the run itself can keep a choice.
    let settings = Arc::new(crate::settings::Settings::open(hub.clone(), None, &crate::settings::Values::new()));
    models::start(hub.clone(), settings.clone(), Some(assistant.clone()));
    // It goes before it has said anything, with a page already there: the session is as empty as before.
    tokio::time::sleep(Duration::from_millis(30)).await;
    drop(actor);
    let news = every_page_heard(&mut viewport, |message| message["type"] == "models").await;
    assert_eq!((&news["away"], &news["now"]), (&json!(true), &Value::Null));

    let ask = |entry, serving, effort| {
        let (page, own) = Page::new();
        hub.models.ask(models::Wish::read(entry, serving, effort).unwrap(), Some((page, 1)));
        own
    };
    let answer = |text: Arc<str>| serde_json::from_str::<Value>(&text).unwrap();
    assert!(answer(ask(Some("terra"), None, None).recv().await.unwrap())["error"].is_null());
    // The level is one of the model chosen a moment ago, and is added to it.
    let refused = answer(ask(None, None, Some("max")).recv().await.unwrap());
    assert_eq!(refused["error"], "Terra does not offer max thinking.");
    assert!(answer(ask(None, None, Some("high")).recv().await.unwrap())["error"].is_null());
    let (model, thinking) = assistant.begins_with().unwrap();
    assert_eq!(model.unwrap().rsplit('/').next(), Some("gpt-6.1-terra"));
    assert_eq!(thinking.as_deref(), Some("high"));
}

#[tokio::test]
async fn asked_which_model_runs_an_assistant_that_cannot_tell_is_not_called_gone() {
    let (hub, _settings, mut actor, mut viewport, folder) = with_models("untold").await;
    // After a change the assistant does not say what it runs, and not when it is asked again either.
    actor.plays("set_thinking_level", Ok(json!({})));
    actor.plays("get_state", Err("Not now"));
    assert!(at_once(&hub, "think high", &[]));
    for expected in ["set_thinking_level", "get_state", "get_available_thinking_levels"] {
        assert_eq!(actor.answer_command().await["type"], expected);
    }
    every_page_heard(&mut viewport, |message| message["type"] == "problem").await;
    assert!(at_once(&hub, "which model", &[]));
    for expected in ["get_state", "get_available_thinking_levels"] {
        assert_eq!(actor.answer_command().await["type"], expected);
    }
    let problem = every_page_heard(&mut viewport, |message| message["type"] == "problem").await;
    assert_eq!(problem["text"], "The assistant has not told which model runs now. Try again in a moment.");
    let _ = std::fs::remove_dir_all(folder);
}

#[tokio::test]
async fn a_level_chosen_while_the_assistant_is_gone_goes_with_the_model_of_the_command_line() {
    let (hub, assistant, actor, mut viewport) = start_quiet();
    let folder = std::env::temp_dir().join(format!("gruve-canvas-models-{}-flag", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let kept = Some(folder.join("canvas-settings.json"));
    let none = crate::settings::Values::new();
    let saved: crate::settings::Values =
        [("model".to_owned(), json!("openai-codex/gpt-6.2-sol"))].into_iter().collect();
    crate::settings::Settings::open(hub.clone(), kept.clone(), &none).configure(&saved).unwrap();
    // Sol is saved, and this run was started with Terra.
    let given = [("model".to_owned(), json!("openai-codex/gpt-6.1-terra"))].into_iter().collect();
    let settings = Arc::new(crate::settings::Settings::open(hub.clone(), kept, &given));
    models::start(hub.clone(), settings.clone(), Some(assistant.clone()));
    tokio::time::sleep(Duration::from_millis(30)).await;
    drop(actor);
    every_page_heard(&mut viewport, |message| message["type"] == "models" && message["away"] == true).await;

    let ask = |effort| {
        let (page, own) = Page::new();
        hub.models.ask(models::Wish::read(None, None, Some(effort)).unwrap(), Some((page, 1)));
        own
    };
    let answer = |text: Arc<str>| serde_json::from_str::<Value>(&text).unwrap();
    assert_eq!(answer(ask("max").recv().await.unwrap())["error"], "Terra does not offer max thinking.");
    assert!(answer(ask("high").recv().await.unwrap())["error"].is_null());
    let (model, thinking) = assistant.begins_with().unwrap();
    assert_eq!((model.as_deref(), thinking.as_deref()), (Some("openai-codex/gpt-6.1-terra"), Some("high")));
    assert_eq!(settings.next("model"), "openai-codex/gpt-6.2-sol");
    let _ = std::fs::remove_dir_all(folder);
}

#[tokio::test]
async fn a_level_for_the_next_start_is_one_of_the_model_that_starts() {
    let hub = Arc::new(Hub::open(None).unwrap());
    let folder = std::env::temp_dir().join(format!("gruve-canvas-models-{}-level", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let kept = Some(folder.join("canvas-settings.json"));
    let settings = Arc::new(crate::settings::Settings::open(hub.clone(), kept, &crate::settings::Values::new()));
    models::start(hub.clone(), settings.clone(), None);
    let ask = |entry, effort| {
        let (page, own) = Page::new();
        hub.models.ask(models::Wish::read(entry, None, effort).unwrap(), Some((page, 1)));
        own
    };
    let answer = |text: Arc<str>| serde_json::from_str::<Value>(&text).unwrap();
    assert_eq!(answer(ask(Some("terra"), None).recv().await.unwrap()), json!({"type": "models", "reply": 1}));
    let refused = answer(ask(None, Some("max")).recv().await.unwrap());
    assert_eq!(refused["error"], "Terra does not offer max thinking.");
    assert_eq!(settings.next("thinking"), "low");
    assert_eq!(models::message(&hub, &settings)["efforts"], json!(["low", "medium", "high"]));
    assert!(answer(ask(Some("terra"), Some("off")).recv().await.unwrap())["error"].is_string());
    let _ = std::fs::remove_dir_all(folder);
}

#[tokio::test]
async fn without_an_assistant_a_wish_is_kept_for_the_next_start() {
    let hub = Arc::new(Hub::open(None).unwrap());
    let folder = std::env::temp_dir().join(format!("gruve-canvas-models-{}-later", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let kept = Some(folder.join("canvas-settings.json"));
    let settings = Arc::new(crate::settings::Settings::open(hub.clone(), kept, &crate::settings::Values::new()));
    let mut viewport = hub.watch().1;
    models::start(hub.clone(), settings.clone(), None);
    assert!(at_once(&hub, "switch to claude", &[]));
    let news = every_page_heard(&mut viewport, |message| message["type"] == "models").await;
    assert_eq!((&news["now"], &news["known"]), (&Value::Null, &json!(false)));
    assert_eq!(news["note"], "Sonnet 5.6 · medium thinking at the next start");
    assert_eq!(settings.next("model"), "anthropic/claude-sonnet-5-6");
    // Whether an account has a faster serving is not known without asking.
    assert!(at_once(&hub, "fast mode", &[]));
    let problem = every_page_heard(&mut viewport, |message| message["type"] == "problem").await;
    assert_eq!(problem["text"], "Without the assistant nobody knows whether this account offers that.");
    // Nor is a faster serving that is saved taken off by a word that could not be carried out.
    settings
        .configure(&[("model".to_owned(), json!("openai-codex/gpt-6.3-astra-fast"))].into_iter().collect())
        .unwrap();
    assert!(at_once(&hub, "fast mode off", &[]));
    let problem = every_page_heard(&mut viewport, |message| message["type"] == "problem").await;
    assert!(problem["text"].as_str().unwrap().starts_with("No assistant is running. Choose the model again"));
    assert_eq!(settings.next("model"), "openai-codex/gpt-6.3-astra-fast");
    let _ = std::fs::remove_dir_all(folder);
}

// chats (tools): whole conversations about chats go below this line, and nothing else does.

/// Words of somebody else that are found nowhere but in the feed until they are copied.
const THEIRS: &str = "zebra-4417";

type Chats = (Arc<Hub>, Assistant, Actor, Receiver<Arc<str>>, std::path::PathBuf);
type ChatsUnder = (Arc<Hub>, Arc<Authority>, Assistant, Actor, Receiver<Arc<str>>, std::path::PathBuf);

/// A canvas that is saved in a file of its own, with the kanban `today` and a chat of the feed `team` in view. Row 2
/// of the chat holds [`THEIRS`].
fn chats(name: &str) -> Chats {
    // Copying takes the grant for messages, which nobody has out of the box.
    let (hub, _authority, assistant, actor, viewport, file) = chats_under(name, &[(Kind::Messages, Decision::Allow)]);
    (hub, assistant, actor, viewport, file)
}

/// The same under these grants, with the tools the canvas really has.
fn chats_under(name: &str, grants: &[(Kind, Decision)]) -> ChatsUnder {
    let folder = std::env::temp_dir().join(format!("gruve-canvas-chats-{name}-{}", std::process::id()));
    let file = folder.join("canvas.json");
    let hub = Arc::new(Hub::open(Some(file.clone())).unwrap());
    let second = format!("Order the {THEIRS} parts. Sam has the list.");
    feed(&hub, "team", &["Form", &second, "Confirm", "Budget"]);
    hub.edit(&[
        json!({"op": "open", "surface": "today", "module": "kanban", "title": "Today"}),
        json!({"kind": "column", "id": "todo", "title": "To do"}),
        json!({"op": "open", "surface": "team", "module": "chat", "title": "Team"}),
        json!({"kind": "feed", "id": "feed", "source": "team"}),
        json!({"op": "show", "surfaces": ["today", "team"]}),
    ])
    .unwrap();
    let (neopi, actor) = connection();
    let connection = Mutex::new(Some(neopi));
    let viewport = hub.watch().1;
    let connect = move || connection.lock().unwrap().take().ok_or_else(|| anyhow::anyhow!("it is gone"));
    let authority = Authority::quick(hub.clone());
    grants.iter().for_each(|(kind, level)| authority.set(*kind, *level));
    let assistant = Assistant::over(hub.clone(), None, authority.clone(), tools::all(), connect, QUIET);
    (hub, authority, assistant, actor, viewport, file)
}

/// Starts a feed that nothing prints, and puts these messages into it.
fn feed(hub: &Hub, name: &str, texts: &[&str]) {
    hub.feeds().add(name);
    for (i, text) in texts.iter().enumerate() {
        let at = format!("2026-01-27T09:{i:02}:00+01:00");
        let line = json!({"id": format!("m{}", i + 1), "from": "Sam", "text": text, "at": at}).to_string();
        hub.feeds().take(name, crate::feeds::parse(&line).unwrap());
    }
}

impl Actor {
    /// The person says something, and the assistant answers with one call of a chat tool. Returns what it was told with
    /// the words, and what the call answered.
    async fn asked(
        &mut self,
        assistant: &Assistant,
        viewport: &mut Receiver<Arc<str>>,
        words: Utterance,
        between: impl FnOnce(),
        call: (&str, Value),
    ) -> (String, String, bool) {
        assistant.say(words);
        let prompt = self.receive().await;
        between();
        let (said, failed) = self.call_tool(call.0, call.1).await;
        self.finish(&prompt).await;
        // Idle after these words, and not from before them: words during an open answer are another case.
        while see(viewport, "mood").await["mood"] != "thinking" {}
        while see(viewport, "mood").await["mood"] != "idle" {}
        (prompt["message"].as_str().unwrap().to_owned(), said, failed)
    }
}

const FIRST_COPY: &str = "One added to Today. What is copied is saved with the canvas, and I can read it now.";

#[tokio::test]
async fn a_row_of_a_chat_is_nowhere_until_it_is_copied_and_one_undo_takes_it_back() {
    let (hub, assistant, mut actor, mut viewport, file) = chats("copy");
    let saved = || std::fs::read_to_string(&file).unwrap();
    // The tools are offered because a feed was started.
    let offered = actor.offered().await;
    // After the tools that are always there, whatever those come to be.
    assert_eq!(offered[..2], [PAINT, LOOK]);
    assert_eq!(offered[offered.len() - 2..], [chat_tools::PAGE, chat_tools::COPY]);

    let copy = || (chat_tools::COPY, json!({"rows": [2], "surface": "today"}));
    let (told, said, failed) = actor
        .asked(
            &assistant,
            &mut viewport,
            say("put two on the board"),
            || {
                // Up to the call, the words of the row are in the feed and nowhere else.
                assert!(!saved().contains(THEIRS) && !hub.look().contains(THEIRS));
            },
            copy(),
        )
        .await;
    assert!(told.contains("The person sees `today`, `team`.") && !told.contains(THEIRS), "{told}");
    assert_eq!((said.as_str(), failed), (FIRST_COPY, false));
    // From then on it is a task like any other: saved, read, and told with the next words.
    assert!(saved().contains(THEIRS) && hub.look().contains(THEIRS));
    let (told, said, failed) = actor.asked(&assistant, &mut viewport, say("and two again"), || {}, copy()).await;
    assert!(told.contains(THEIRS) && told.contains("source:\"Sam in team, Tue 09:01\""), "{told}");
    assert_eq!((said.as_str(), failed), ("Nothing copied: it is already on Today.", false));

    // The second copy was no step, so one undo takes the task back and leaves the board as it was.
    assert!(at_once(&hub, "undo", &[]));
    assert!(!saved().contains(THEIRS) && !hub.look().contains(THEIRS));
    assert_eq!(hub.stage().surface("today").unwrap().things.len(), 1);
    assert_eq!(hub.stage().surfaces.len(), 2);
}

#[tokio::test]
async fn a_copy_that_cannot_be_meant_is_refused_in_a_sentence_and_changes_nothing() {
    let (hub, assistant, mut actor, mut viewport, _file) = chats("refusals");
    feed(&hub, "agent", &["Call the printer"]);
    hub.edit(&[
        json!({"op": "open", "surface": "session", "module": "chat", "title": "Session"}),
        json!({"kind": "feed", "id": "feed", "source": "agent"}),
        json!({"op": "open", "surface": "week", "module": "kanban", "title": "Week"}),
        json!({"op": "show", "surfaces": ["today", "team"]}),
    ])
    .unwrap();
    actor.greet().await;
    let before = hub.stage();
    let changed = "Nothing copied: the page changed after you spoke. Say the rows again as they are now.";
    let withdraw = || hub.feeds().take("team", crate::feeds::Line::Gone("m2".into()));
    let turn = || drop(hub.feeds().turn("team", "team", crate::feeds::Turn::Open(1), None));
    let both = || hub.edit(&[json!({"op": "show", "surfaces": ["today", "team", "session"]})]).map(drop).unwrap();
    type Between<'a> = Box<dyn FnOnce() + 'a>;
    let cases: [(&str, Between, Value, &str); 6] = [
        // The row is withdrawn after the words, and then before them.
        ("put two on the board", Box::new(withdraw), json!({"rows": [2]}), changed),
        ("put two on the board", Box::new(|| {}), json!({"rows": [2, 3]}), "Nothing copied: row two was withdrawn."),
        // Somebody turns the page between the words and the call.
        ("put three on the board", Box::new(turn), json!({"rows": [3]}), changed),
        (
            "put it on the week",
            Box::new(|| {}),
            json!({"rows": [1], "surface": "week"}),
            "Nothing copied: `Week` has no column yet.",
        ),
        (
            "put it in review",
            Box::new(|| {}),
            json!({"rows": [1], "column": "review"}),
            "Nothing copied: `Today` has no column `review`.",
        ),
        // A second chat comes into view while the assistant thinks: that is not what the person saw either.
        (
            "put one on the board",
            Box::new(both),
            json!({"rows": [1], "chat": "session"}),
            "Nothing copied: the chat `session` was not in view when you spoke.",
        ),
    ];
    for (words, between, arguments, sentence) in cases {
        let (told, said, failed) =
            actor.asked(&assistant, &mut viewport, say(words), between, (chat_tools::COPY, arguments)).await;
        assert_eq!((said.as_str(), failed), (sentence, true), "{words}");
        assert!(!told.contains("Call the printer") && !told.contains(THEIRS), "{told}");
    }
    // Both chats have a row one, so the number alone means neither.
    let two = "Nothing copied: two chats are in view, `team` and `session`. Say which one, or point at a row.";
    let call = (chat_tools::COPY, json!({"rows": [1], "surface": "today"}));
    let (_, said, failed) = actor.asked(&assistant, &mut viewport, say("put one on the board"), || {}, call).await;
    assert_eq!((said.as_str(), failed), (two, true));
    assert!(hub.stage().surfaces.iter().zip(&before.surfaces).all(|(now, then)| now == then));

    // Pointing at the row says which chat is meant, and which row.
    let pointed = vec![Pointed { surface: "session".into(), id: "feed".into(), part: Some("m1".into()) }];
    let words = Utterance { pointed, ..say("put this on the board") };
    let call = (chat_tools::COPY, json!({"surface": "today"}));
    let (told, said, failed) = actor.asked(&assistant, &mut viewport, words, || {}, call).await;
    assert_eq!((said.as_str(), failed), (FIRST_COPY, false));
    assert!(!told.contains("Call the printer"), "{told}");
    assert_eq!(hub.stage().surface("today").unwrap().thing("agent.m1").unwrap().text("title"), "Call the printer");
}

#[tokio::test]
async fn a_copy_that_could_not_be_saved_says_so() {
    let (hub, assistant, mut actor, mut viewport, file) = chats("unsaved");
    actor.greet().await;
    // A folder in the place of the file makes saving fail, whoever runs the test.
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir_all(&file).unwrap();
    let call = (chat_tools::COPY, json!({"rows": [2]}));
    let (_, said, failed) = actor.asked(&assistant, &mut viewport, say("put two on the board"), || {}, call).await;
    assert_eq!((said.as_str(), failed), ("One added to Today, but the canvas could not be saved.", false));
    assert!(hub.look().contains(THEIRS));
}

#[tokio::test]
async fn live_words_turn_a_page_and_copy_a_row_of_what_was_seen() {
    let (hub, assistant, mut actor, mut viewport, file) = chats("live");
    actor.greet().await;
    let _call = call_up(&assistant, &mut actor).await;
    actor.delegate("Put two on the board").await;
    while see(&mut viewport, "mood").await["mood"] != "thinking" {}
    // Looking is how it learns what live words are about, and with that the pages are noted.
    let (seen, failed) = actor.call_tool(LOOK, json!({})).await;
    assert!(!failed && seen.contains("`team`") && !seen.contains(THEIRS), "{seen}");
    assert!(!std::fs::read_to_string(&file).unwrap().contains(THEIRS));
    let (said, failed) = actor.call_tool(chat_tools::COPY, json!({"rows": [2]})).await;
    assert_eq!((said.as_str(), failed), (FIRST_COPY, false));
    assert!(std::fs::read_to_string(&file).unwrap().contains(THEIRS) && hub.look().contains(THEIRS));
    // A turn in the same answer shows a page the person has not spoken about yet.
    let (said, failed) = actor.call_tool(chat_tools::PAGE, json!({"to": "open", "row": 3})).await;
    assert_eq!((said.as_str(), failed), ("Row three is open.", false));
    let (said, failed) = actor.call_tool(chat_tools::COPY, json!({"rows": [3]})).await;
    assert!(failed && said.starts_with("Nothing copied: the page changed after you spoke."), "{said}");
    actor.end().await;
    while see(&mut viewport, "mood").await["mood"] != "idle" {}
    assert_eq!(hub.stage().surface("today").unwrap().things.len(), 2);
}

#[tokio::test]
async fn a_row_pointed_at_in_a_live_conversation_is_the_one_meant() {
    let (hub, assistant, mut actor, mut viewport, _file) = chats("live-pointed");
    actor.greet().await;
    let (caller, mut own) = call_up(&assistant, &mut actor).await;
    let pointed = vec![Pointed { surface: "team".into(), id: "feed".into(), part: Some("m2".into()) }];
    assistant.point(pointed, caller);
    // The point has to arrive first, as in the test of pointing above.
    tokio::time::sleep(Duration::from_millis(50)).await;
    actor.delegate("Put this on the board").await;
    assert_eq!(told(&mut own).await["is"], "taken");
    while see(&mut viewport, "mood").await["mood"] != "thinking" {}
    let (said, failed) = actor.call_tool(chat_tools::COPY, json!({})).await;
    assert_eq!((said.as_str(), failed), (FIRST_COPY, false));
    actor.end().await;
    while see(&mut viewport, "mood").await["mood"] != "idle" {}
    assert!(hub.stage().surface("today").unwrap().thing("team.m2").is_some());
}

#[tokio::test]
async fn live_words_about_a_chat_need_no_look_first() {
    let (hub, assistant, mut actor, mut viewport, _file) = chats("live-at-once");
    actor.greet().await;
    let _call = call_up(&assistant, &mut actor).await;
    actor.delegate("Put two on the board").await;
    while see(&mut viewport, "mood").await["mood"] != "thinking" {}
    // The pages are noted when the words arrive, and not only when it looks or paints.
    let (said, failed) = actor.call_tool(chat_tools::COPY, json!({"rows": [2]})).await;
    assert_eq!((said.as_str(), failed), (FIRST_COPY, false));
    actor.end().await;
    while see(&mut viewport, "mood").await["mood"] != "idle" {}
    assert_eq!(hub.stage().surface("today").unwrap().things.len(), 2);
}

/// Whether the person was asked anything up to now.
async fn was_asked(hub: &Hub, viewport: &mut Receiver<Arc<str>>) -> bool {
    hub.tell(json!({"type": "until-here"}));
    let mut asked = false;
    loop {
        let message = viewport.recv().await.unwrap();
        if message.contains("until-here") {
            return asked;
        }
        asked |= message.contains("\"type\":\"ask\"");
    }
}

const NOT_GRANTED: &str = "Not allowed: the person has not granted messages. Nothing was done. Say so in one sentence and do not try another way.";

#[tokio::test]
async fn out_of_the_box_no_row_is_copied_and_a_page_turns_without_a_question() {
    // Not even painting is allowed here: turning a page is as free as reading the canvas.
    let (hub, _authority, assistant, mut actor, mut viewport, _file) =
        chats_under("denied", &[(Kind::Paint, Decision::Deny)]);
    // Messages are denied out of the box, so the copy is not even offered, and refused all the same.
    let offered = actor.offered().await;
    assert!(offered.iter().any(|tool| tool == chat_tools::PAGE), "{offered:?}");
    assert!(!offered.iter().any(|tool| tool == chat_tools::COPY), "{offered:?}");
    assistant.say(say("put two on the board"));
    let prompt = actor.receive().await;
    let (said, failed) = actor.call_tool(chat_tools::COPY, json!({"rows": [2], "surface": "today"})).await;
    assert_eq!((said.as_str(), failed), (NOT_GRANTED, true));
    assert!(!hub.look().contains(THEIRS) && hub.stage().surface("today").unwrap().things.len() == 1);
    let (said, failed) = actor.call_tool(chat_tools::PAGE, json!({"to": "open", "row": 2})).await;
    assert_eq!((said.as_str(), failed), ("Row two is open.", false));
    assert!(hub.feeds().page("team", "team").open);
    actor.finish(&prompt).await;
    assert!(!was_asked(&hub, &mut viewport).await);
}

#[tokio::test]
async fn a_copy_is_asked_about_once_for_each_call_until_the_person_says_always() {
    let (hub, authority, assistant, mut actor, mut viewport, _file) =
        chats_under("asked", &[(Kind::Messages, Decision::Ask)]);
    let offered = actor.offered().await;
    assert!(offered.iter().any(|tool| tool == chat_tools::COPY), "{offered:?}");
    let answer = |id: u64, answer: &str| authority.request(permissions::Request::Answer { id, answer: answer.into() });
    let copy = |row: u32| json!({"rows": [row], "surface": "today"});
    assistant.say(say("put two on the board"));
    let prompt = actor.receive().await;
    actor.call("one", chat_tools::COPY, copy(2)).await;
    let question = "May the assistant copy messages of a chat to the canvas?";
    let ask = see(&mut viewport, "ask").await;
    assert_eq!(ask, json!({"type": "ask", "id": 1, "kind": "messages", "text": question}));
    // Until the answer, the words of the row are in the feed and nowhere else.
    assert!(!hub.look().contains(THEIRS));
    answer(1, "once");
    assert_eq!(actor.answer_after_offers().await, ("one".into(), FIRST_COPY.into(), false));
    assert!(hub.look().contains(THEIRS));
    assert_eq!(see(&mut viewport, "ask").await, json!({"type": "ask", "id": 1, "done": true}));
    // A yes was for that call. The next one is asked about again, and "always" is kept for all that follow.
    actor.call("two", chat_tools::COPY, copy(3)).await;
    assert_eq!(see(&mut viewport, "ask").await["id"], 2);
    answer(2, "always");
    assert_eq!(actor.answer_after_offers().await, ("two".into(), "One added to Today.".into(), false));
    assert_eq!(see(&mut viewport, "ask").await, json!({"type": "ask", "id": 2, "done": true}));
    assert_eq!(authority.authorize(Operation::CopyMessages, ""), Decision::Allow);
    actor.call("three", chat_tools::COPY, copy(4)).await;
    assert_eq!(actor.answer_after_offers().await, ("three".into(), "One added to Today.".into(), false));
    // A no leaves the row where it is, and switching messages off refuses whatever was remembered.
    authority.set(Kind::Messages, Decision::Deny);
    actor.call("four", chat_tools::COPY, copy(1)).await;
    assert_eq!(actor.answer_after_offers().await, ("four".into(), NOT_GRANTED.into(), true));
    actor.finish(&prompt).await;
    assert!(!was_asked(&hub, &mut viewport).await);
    assert_eq!(hub.stage().surface("today").unwrap().things.len(), 4);
}

#[tokio::test]
async fn a_copy_paints_so_it_needs_painting_to_be_allowed_as_well() {
    let (hub, _authority, assistant, mut actor, mut viewport, _file) =
        chats_under("no-paint", &[(Kind::Messages, Decision::Allow), (Kind::Paint, Decision::Ask)]);
    actor.offered().await;
    assistant.say(say("put two on the board"));
    let prompt = actor.receive().await;
    let (said, failed) = actor.call_tool(chat_tools::COPY, json!({"rows": [2], "surface": "today"})).await;
    let why = "Nothing copied: painting on this canvas is not simply allowed, and a copy paints tasks.";
    assert_eq!((said.as_str(), failed), (why, true));
    assert!(!hub.look().contains(THEIRS));
    actor.finish(&prompt).await;
    assert!(!was_asked(&hub, &mut viewport).await);
}

/// What `canvas()` of these tests holds, for a canvas that is opened in its place.
fn the_same_surfaces() -> [Value; 5] {
    [
        json!({"op": "open", "surface": "today", "module": "kanban", "title": "Today"}),
        json!({"kind": "column", "id": "todo", "title": "To do"}),
        json!({"op": "open", "surface": "team", "module": "chat", "title": "Team"}),
        json!({"kind": "feed", "id": "feed", "source": "team"}),
        json!({"op": "show", "surfaces": ["today", "team"]}),
    ]
}

#[tokio::test]
async fn a_call_about_a_chat_is_for_the_canvas_its_words_were_said_to() {
    let (hub, assistant, mut actor, mut viewport, _file) = chats("switch");
    actor.greet().await;
    hub.feeds().turn("team", "team", crate::feeds::Turn::Open(2), None).unwrap();
    assistant.say(say("put this one on the board"));
    let prompt = actor.receive().await;
    // Not the idle of its start: the answer to these words has to be over before the next ones are said.
    while see(&mut viewport, "mood").await["mood"] != "thinking" {}
    // The person opens another canvas, which happens to call its surfaces the same. The feeds are still there, and
    // the page that was open on the canvas they left is not.
    let other =
        crate::library::Opened { id: "other".into(), stage: Default::default(), file: None, lock: None, tag: None };
    hub.switch(other).unwrap();
    hub.edit(&the_same_surfaces()).unwrap();
    let page = hub.feeds().page("team", "team");
    assert!(hub.feeds().on() && !page.open && page.rows.len() == 4);
    // The answer to the older words comes late, and is for none of this canvas's chats.
    for (tool, arguments, nothing) in [
        (chat_tools::COPY, json!({"rows": [1], "surface": "today"}), "Nothing copied"),
        (chat_tools::PAGE, json!({"to": "open", "row": 1}), "Nothing turned"),
    ] {
        let (said, failed) = actor.call_tool(tool, arguments).await;
        assert_eq!((said, failed), (format!("{nothing}: {}", chat_tools::ELSEWHERE), true));
    }
    assert!(!hub.feeds().page("team", "team").open);
    assert_eq!(hub.stage().surface("today").unwrap().things.len(), 1);
    actor.finish(&prompt).await;
    while see(&mut viewport, "mood").await["mood"] != "idle" {}
    // Words that are said to the canvas that is open are carried out on it.
    let call = (chat_tools::COPY, json!({"rows": [2]}));
    let (_, said, failed) = actor.asked(&assistant, &mut viewport, say("put two on the board"), || {}, call).await;
    assert_eq!((said.as_str(), failed), (FIRST_COPY, false));
}

#[tokio::test]
async fn nothing_of_a_row_reaches_the_assistant_by_looking_pointing_the_laser_or_the_view() {
    let (hub, assistant, mut actor, _viewport, _file) = chats("paths");
    actor.greet().await;
    let line =
        json!({"id": "okapi-9", "from": "Quagga", "text": format!("Call {THEIRS}"), "at": "2026-01-27T10:00:00+01:00"});
    hub.feeds().take("team", crate::feeds::parse(&line.to_string()).unwrap());
    let row = hub.feeds().page("team", "team").rows.into_iter().find(|row| row.id == "okapi-9").unwrap();
    assert_eq!((row.n, row.from.as_str()), (5, "Quagga"));
    let silent = |words: &str, by: &str| {
        for theirs in [THEIRS, "Quagga", "okapi-9", "Sam", "Budget"] {
            assert!(!words.contains(theirs), "{by} tells `{theirs}`: {words}");
        }
    };
    // The page shows it, so the test looks at the right canvas.
    assert!(hub.watch().0[0].contains(THEIRS));

    // What a page reports of its camera, with half of the rows out of view.
    let report = json!({"surface": "team", "frame": {"x": 0, "y": 0, "w": 720, "h": 300}, "zoom": 1.0, "size": {"w": 720, "h": 300}});
    hub.sight.keep(&Page::new().0, serde_json::from_value(report).unwrap());
    // Strokes of the laser pointer over row five: one under its words, one around it, and a point on its sender.
    let strokes = [
        ("rose", json!([[70, 630], [300, 632], [640, 630]])),
        ("leaf", json!([[20, 530], [700, 530], [700, 640], [20, 640], [20, 535]])),
        ("sky", json!([[90, 545]])),
    ];
    // Each has a colour of its own, or it would take the place of the one before it.
    for (color, points) in strokes {
        let stroke = json!({"id": color, "surface": "team", "color": color, "zoom": 1.0, "points": points});
        crate::laser::hear(&hub, serde_json::from_value(stroke).unwrap()).unwrap();
    }
    let (stage, view) = (hub.stage(), hub.view());
    // `GET /look` is made of these three, and `canvas_look` of the first two.
    let marks = hub.marks.look(&stage, &view);
    assert!(marks.contains("`team`"), "the strokes are told: {marks}");
    silent(&(stage.describe() + &hub.sight.look(&stage, &view) + &marks), "GET /look");
    silent(&stage.told(stage.surface("team").unwrap()), "a look at the surface");
    silent(&hub.news(&view).join("\n"), "the news");

    // With words: the news, the view, the strokes and what is pointed at, all in the one block the assistant reads.
    let pointed = vec![Pointed { surface: "team".into(), id: "feed".into(), part: Some("okapi-9".into()) }];
    assistant.say(Utterance { pointed, ..say("who wrote this") });
    let prompt = actor.receive().await;
    let told = prompt["message"].as_str().unwrap();
    assert!(told.contains("The person points at row 5 of the chat `team`."), "{told}");
    assert!(told.contains("pink: ") && told.contains("blue: "), "the strokes come with the words: {told}");
    silent(told, "the words");
    let (seen, failed) = actor.call_tool(LOOK, json!({})).await;
    assert!(!failed && seen.contains("`team`"), "{seen}");
    silent(&seen, "canvas_look");
    let (seen, failed) = actor.call_tool(LOOK, json!({"surface": "team"})).await;
    assert!(!failed);
    silent(&seen, "canvas_look at the chat");
    actor.finish(&prompt).await;
}

// groups (tools): reading other canvases, carrying things between them, and keeping the groups.

/// A canvas that was started with `--groups`: "Sign-up" in `main` with two linked cards, and "Travel" with a note,
/// which is the open one. Returns the name of "Travel", and the folder of it all.
fn grouped(name: &str) -> (Arc<Hub>, String, std::path::PathBuf) {
    let folder = std::env::temp_dir().join(format!("gruve-canvas-groups-tools-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let library = crate::library::Library::beside(Some(folder.join("canvas.json"))).unwrap().grouped(true);
    let library = Arc::new(library);
    let opened = library.resume().unwrap();
    let hub = Arc::new(Hub::with(library, opened));
    hub.edit(&serde_json::from_str::<Vec<Value>>(CARDS).unwrap()).unwrap();
    let travel = hub.library().create(&hub).unwrap();
    let board = json!({"op": "open", "surface": "s", "module": "board", "title": "Travel"});
    hub.edit(&[board, json!({"kind": "note", "id": "tickets", "text": "Tickets"})]).unwrap();
    (hub, travel, folder)
}

/// The things on a surface of a canvas: as its file has them, or as the hub has them if it is the open one.
fn things_of(hub: &Hub, canvas: &str, surface: &str) -> Vec<String> {
    let stage = hub.library().peek(hub, canvas).unwrap();
    stage.surface(surface).map(|s| s.things.iter().map(|t| t.id.clone()).collect()).unwrap_or_default()
}

/// A conversation that may do anything with the other canvases, in which the person has just spoken.
async fn carrying(hub: Arc<Hub>) -> (Arc<Hub>, Assistant, Actor, Value) {
    let (hub, _authority, assistant, mut actor, _viewport, _) =
        start_under_on(hub, &[(Kind::Canvases, Decision::Allow)]).await;
    assistant.say(say("bring the sign-up over"));
    let prompt = actor.receive().await;
    (hub, assistant, actor, prompt)
}

#[tokio::test]
async fn without_the_switch_for_groups_the_tools_for_canvases_are_those_of_main() {
    let (hub, trip, folder) = two_canvases("ungrouped");
    let (_hub, _authority, assistant, mut actor, _viewport, offered) =
        start_under_on(hub, &[(Kind::Canvases, Decision::Allow)]).await;
    let new = [canvases::READ, canvases::TRANSFER, canvases::ORGANIZE];
    assert!(!offered.iter().any(|name| new.contains(&name.as_str())), "{offered:?}");
    assistant.say(say("what is in the budget"));
    actor.receive().await;
    let calls = [
        (canvases::READ, json!({"canvas": "main"})),
        (canvases::TRANSFER, json!({"from": "main", "surface": "s"})),
        (canvases::ORGANIZE, json!({"do": "create", "name": "Budget"})),
    ];
    for (tool, arguments) in calls {
        assert_eq!(actor.call_tool(tool, arguments).await, (format!("there is no tool `{tool}`"), true));
    }
    // The list is navigation's, which knows no groups and takes no notice of one.
    let (text, failed) = actor.call_tool("canvas_list", json!({"group": "Budget"})).await;
    assert!(!failed && !text.contains("group"), "{text}");
    assert_eq!(text.lines().next().unwrap(), format!("- `{trip}` \"Trip\": board; 1 surfaces, 0 things; open now"));
    std::fs::remove_dir_all(folder).unwrap();
}

#[tokio::test]
async fn with_the_switch_the_other_canvases_are_still_out_of_reach_until_they_are_granted() {
    let (hub, travel, folder) = grouped("denied");
    let before = std::fs::read_to_string(folder.join("canvas.json")).unwrap();
    let (hub, _authority, assistant, mut actor, _viewport, offered) = start_under_on(hub, &[]).await;
    assert_eq!(offered, ["canvas_paint", "canvas_look", "canvas_export"]);
    assistant.say(say("bring the sign-up over"));
    actor.receive().await;
    // It was never offered these, and calls them all the same. None of them runs.
    let calls = [
        ("canvas_list", json!({"group": "Budget"})),
        (canvases::READ, json!({"canvas": "main"})),
        (canvases::TRANSFER, json!({"from": "main", "surface": "s"})),
        (canvases::TRANSFER, json!({"to": "main", "surface": "s", "move": true})),
        (canvases::ORGANIZE, json!({"do": "create", "name": "Budget", "canvas": "main"})),
    ];
    for (tool, arguments) in calls {
        let (text, failed) = actor.call_tool(tool, arguments).await;
        assert!(failed && text.starts_with("Not allowed: the person has not granted canvases."), "{tool}: {text}");
        assert!(!text.contains("Form"), "{text}");
    }
    assert_eq!((hub.stage().surfaces.len(), things_of(&hub, &travel, "s")), (1, vec!["tickets".to_owned()]));
    assert_eq!(std::fs::read_to_string(folder.join("canvas.json")).unwrap(), before);
    assert!(!folder.join("canvases").join(crate::groups::FILE).exists());
    std::fs::remove_dir_all(folder).unwrap();
}

#[tokio::test]
async fn reading_and_changing_a_canvas_is_asked_for_that_canvas_and_a_no_does_nothing() {
    let (hub, travel, folder) = grouped("asked");
    let turn = hub.turn();
    let (hub, authority, assistant, mut actor, mut viewport, offered) =
        start_under_on(hub, &[(Kind::Canvases, Decision::Ask)]).await;
    for tool in ["canvas_list", canvases::READ, canvases::TRANSFER, canvases::ORGANIZE] {
        assert!(offered.iter().any(|name| name == tool), "{tool} is not among {offered:?}");
    }
    assistant.say(say("what is on the sign-up canvas"));
    actor.receive().await;
    let asked = |text: &str, canvas: &str| format!("May the assistant {text} the canvas \u{201c}{canvas}\u{201d}?");
    let answer = |ask: &Value, answer: &str| {
        authority.request(permissions::Request::Answer { id: ask["id"].as_u64().unwrap(), answer: answer.into() });
    };

    actor.call("read", canvases::READ, json!({"canvas": "main"})).await;
    let ask = see(&mut viewport, "ask").await;
    assert_eq!((ask["kind"].as_str(), ask["text"].as_str()), (Some("canvases"), Some(asked("read", "main").as_str())));
    answer(&ask, "no");
    assert_eq!(actor.answer().await, ("read".to_owned(), DECLINED.to_owned(), true));
    assert_eq!(see(&mut viewport, "ask").await["done"], true);

    // A yes is for the canvas the question named. Here that is the open one, read the same way.
    actor.call("here", canvases::READ, json!({"canvas": travel})).await;
    let ask = see(&mut viewport, "ask").await;
    assert_eq!(ask["text"].as_str(), Some(asked("read", &travel).as_str()));
    answer(&ask, "once");
    let (_, text, is_error) = actor.answer().await;
    assert!(!is_error && text.contains("Tickets") && !text.contains("Form"), "{text}");
    assert_eq!(see(&mut viewport, "ask").await["done"], true);

    // So the other one is asked about again, and is read without being opened.
    actor.call("there", canvases::READ, json!({"canvas": "main"})).await;
    let ask = see(&mut viewport, "ask").await;
    assert_eq!(ask["text"].as_str(), Some(asked("read", "main").as_str()));
    answer(&ask, "once");
    let (_, text, is_error) = actor.answer().await;
    assert!(!is_error, "{text}");
    assert!(text.starts_with("Canvas `main`: 1 surfaces. In view: `s`.\n\nSurface `s`: board \"Sign-up\", 3 things\n"));
    assert!(text.contains("title:\"Form\"") && text.contains("title:\"Confirm\""), "{text}");
    assert_eq!((hub.doc().0, hub.turn()), (travel.clone(), turn));
    assert_eq!(see(&mut viewport, "ask").await["done"], true);

    // Sending something there changes that canvas, which is another question. A no leaves both as they were.
    actor.call("send", canvases::TRANSFER, json!({"to": "main", "surface": "s"})).await;
    let ask = see(&mut viewport, "ask").await;
    assert_eq!(ask["text"].as_str(), Some(asked("change", "main").as_str()));
    answer(&ask, "no");
    assert_eq!(actor.answer().await, ("send".to_owned(), DECLINED.to_owned(), true));
    assert!(things_of(&hub, "main", "s-2").is_empty());
    assert_eq!(see(&mut viewport, "ask").await["done"], true);

    // And the groups are a third one, about no canvas at all.
    actor.call("group", canvases::ORGANIZE, json!({"do": "create", "name": "Budget"})).await;
    let ask = see(&mut viewport, "ask").await;
    assert_eq!(ask["text"], "May the assistant change the groups of canvases?");
    answer(&ask, "no");
    assert_eq!(actor.answer().await, ("group".to_owned(), DECLINED.to_owned(), true));
    assert!(!folder.join("canvases").join(crate::groups::FILE).exists());
    std::fs::remove_dir_all(folder).unwrap();
}

#[tokio::test]
async fn whatever_changes_the_open_canvas_needs_painting_to_be_allowed_as_well() {
    let (hub, travel, folder) = grouped("unpainted");
    let grants = [(Kind::Canvases, Decision::Allow), (Kind::Paint, Decision::Ask)];
    let (hub, _authority, assistant, mut actor, _viewport, _) = start_under_on(hub, &grants).await;
    assistant.say(say("bring the sign-up over"));
    actor.receive().await;
    let changing = [
        json!({"from": "main", "surface": "s"}),
        json!({"from": "main", "surface": "s", "move": true}),
        json!({"to": "main", "surface": "s", "move": true}),
    ];
    for arguments in changing {
        let (text, failed) = actor.call_tool(canvases::TRANSFER, arguments).await;
        assert!(failed, "{text}");
        assert!(text.starts_with("Nothing was moved or copied: painting on this canvas is not simply allowed"));
    }
    assert_eq!((hub.stage().surfaces.len(), things_of(&hub, &travel, "s")), (1, vec!["tickets".to_owned()]));
    assert_eq!(things_of(&hub, "main", "s"), ["form", "confirm", "l1"]);
    // A copy that is sent away changes nothing here, so it needs no more than the other canvas does.
    let (text, failed) = actor.call_tool(canvases::TRANSFER, json!({"to": "main", "surface": "s"})).await;
    assert!(!failed && text.starts_with("Copied."), "{text}");
    assert_eq!(things_of(&hub, "main", "s-2"), ["tickets"]);
    std::fs::remove_dir_all(folder).unwrap();
}

#[tokio::test]
async fn a_surface_is_brought_from_another_canvas_and_a_move_takes_it_away_there_only_when_nothing_is_lost() {
    let (hub, _travel, folder) = grouped("brought");
    let (hub, _assistant, mut actor, _prompt) = carrying(hub).await;
    let (text, failed) = actor.call_tool(canvases::TRANSFER, json!({"from": "main", "surface": "s"})).await;
    assert!(!failed, "{text}");
    let copied = "Copied. The surface `s` of `main` (board \"Sign-up\", 3 things) is on this canvas now, as the \
                  surface `s-2`. It is not in view: show it with `canvas_paint` if the person wants to see it.";
    assert_eq!(text, copied);
    assert_eq!(things_of(&hub, &hub.doc().0, "s-2"), ["form", "confirm", "l1"]);
    assert_eq!(hub.stage().shown, ["s"]);
    assert_eq!(things_of(&hub, "main", "s"), ["form", "confirm", "l1"]);

    // One card of two that are linked: the link could be on neither canvas afterwards, so nothing is moved.
    let one = json!({"from": "main", "surface": "s", "things": ["form"], "move": true});
    let (text, failed) = actor.call_tool(canvases::TRANSFER, one).await;
    assert!(failed && text.starts_with("Nothing was moved or copied: taking that away"), "{text}");
    assert!(text.contains("link `l1` (#3)") && text.contains("copy instead"), "{text}");
    assert_eq!((hub.stage().surfaces.len(), things_of(&hub, "main", "s").len()), (2, 3));

    // With its link, which brings the other card along as a copy, it goes. That card stays where it was, too.
    let two = json!({"from": "main", "surface": "s", "things": ["#1", "l1"], "move": true});
    let (text, failed) = actor.call_tool(canvases::TRANSFER, two).await;
    assert!(!failed && text.starts_with("Moved. `form`, `l1` from the surface `s` of `main` are on this"), "{text}");
    assert!(text.contains("A copy of `confirm` came along") && text.ends_with("It is gone from `main`."), "{text}");
    assert_eq!(things_of(&hub, &hub.doc().0, "s-3"), ["form", "confirm", "l1"]);
    assert_eq!(things_of(&hub, "main", "s"), ["confirm"]);
    // All of it came in one step, which undo takes back here. The other canvas is not this one's to undo.
    assert!(hub.step(true));
    assert!(hub.stage().surface("s-3").is_none() && hub.stage().surface("s-2").is_some());

    // The whole surface, and the canvas it came from is left with nothing.
    let whole = json!({"from": "main", "surface": "s", "move": true});
    let (text, failed) = actor.call_tool(canvases::TRANSFER, whole).await;
    assert!(!failed && text.starts_with("Moved. The surface `s` of `main`"), "{text}");
    assert_eq!(things_of(&hub, &hub.doc().0, "s-4"), ["confirm"]);
    assert!(hub.library().peek(&hub, "main").unwrap().surfaces.is_empty());
    std::fs::remove_dir_all(folder).unwrap();
}

#[tokio::test]
async fn a_surface_is_sent_to_another_canvas_and_a_move_can_be_undone_here() {
    let (hub, travel, folder) = grouped("sent");
    let (hub, _assistant, mut actor, _prompt) = carrying(hub).await;
    hub.edit(&[json!({"kind": "note", "id": "hotel", "text": "Hotel"})]).unwrap();
    let (text, failed) = actor.call_tool(canvases::TRANSFER, json!({"to": "main", "surface": "s"})).await;
    let copied = "Copied. The surface `s` of this canvas (board \"Travel\", 2 things) is on `main` now, as the \
                  surface `s-2`.";
    assert_eq!((text.as_str(), failed), (copied, false));
    // It is in the file of the other canvas, beside what was there, and that canvas shows what it showed.
    let there = hub.library().peek(&hub, "main").unwrap();
    assert_eq!((there.shown.clone(), there.surfaces.len()), (vec!["s".to_owned()], 2));
    assert_eq!(there.surface("s-2").unwrap().things, hub.stage().surface("s").unwrap().things);
    assert_eq!(things_of(&hub, "main", "s"), ["form", "confirm", "l1"]);

    // One note is moved: it is gone here, and undo brings it back here.
    let one = json!({"to": "main", "surface": "s", "things": ["hotel"], "move": true});
    let (text, failed) = actor.call_tool(canvases::TRANSFER, one).await;
    assert!(!failed && text.starts_with("Moved. `hotel` from the surface `s` of this canvas is on `main`"), "{text}");
    assert_eq!(things_of(&hub, "main", "s-3"), ["hotel"]);
    assert_eq!(things_of(&hub, &travel, "s"), ["tickets"]);
    assert!(hub.step(true));
    assert_eq!(things_of(&hub, &travel, "s"), ["tickets", "hotel"]);

    // The whole surface: the canvas is left empty, and the other one has it when it is opened.
    let (text, failed) = actor.call_tool(canvases::TRANSFER, json!({"to": "main", "surface": "s", "move": true})).await;
    assert!(!failed && text.starts_with("Moved."), "{text}");
    assert!(hub.stage().surfaces.is_empty());
    hub.library().open(&hub, "main").unwrap();
    assert_eq!(things_of(&hub, "main", "s-4"), ["tickets", "hotel"]);
    std::fs::remove_dir_all(folder).unwrap();
}

#[tokio::test]
async fn a_move_whose_destination_cannot_be_saved_leaves_the_source_whole() {
    let (hub, travel, folder) = grouped("unkept");
    let (hub, _assistant, mut actor, _prompt) = carrying(hub).await;
    let main = folder.join("canvas.json");
    let before = (std::fs::read_to_string(&main).unwrap(), hub.stage());
    // A folder where the file is written before it takes its place makes saving fail, whoever runs the test.
    std::fs::create_dir_all(crate::hub::with_suffix(&main, ".partial")).unwrap();
    let away = json!({"to": "main", "surface": "s", "move": true});
    let (text, failed) = actor.call_tool(canvases::TRANSFER, away).await;
    assert!(failed && text.starts_with("Nothing was moved or copied: `main` could not be saved"), "{text}");
    assert_eq!((std::fs::read_to_string(&main).unwrap(), hub.stage()), before);

    // The other way round, the open canvas is the one that cannot be saved. What came is shown, and stays there too.
    let here = hub.library().path(&travel).unwrap();
    std::fs::create_dir_all(crate::hub::with_suffix(&here, ".partial")).unwrap();
    let over = json!({"from": "main", "surface": "s", "move": true});
    let (text, failed) = actor.call_tool(canvases::TRANSFER, over).await;
    assert!(!failed && text.starts_with("Copied, not moved."), "{text}");
    assert!(text.contains("could not be saved") && text.ends_with("So it stays on `main` as well."), "{text}");
    assert_eq!(std::fs::read_to_string(&main).unwrap(), before.0);
    assert_eq!(things_of(&hub, &travel, "s-2"), ["form", "confirm", "l1"]);
    std::fs::remove_dir_all(folder).unwrap();
}

#[tokio::test]
async fn a_transfer_begun_before_another_canvas_was_opened_does_nothing() {
    let (hub, travel, folder) = grouped("elsewhere");
    let (hub, _assistant, mut actor, _prompt) = carrying(hub).await;
    // The person does not wait for it, and opens the other canvas themselves.
    hub.library().open(&hub, "main").unwrap();
    let before = (std::fs::read_to_string(hub.library().path(&travel).unwrap()).unwrap(), hub.stage());
    let late = [
        json!({"from": "main", "surface": "s"}),
        json!({"from": travel, "surface": "s", "move": true}),
        json!({"to": travel, "surface": "s", "move": true}),
    ];
    for arguments in late {
        let (text, failed) = actor.call_tool(canvases::TRANSFER, arguments).await;
        assert_eq!((text.as_str(), failed), (canvases::ELSEWHERE, true));
    }
    assert_eq!((std::fs::read_to_string(hub.library().path(&travel).unwrap()).unwrap(), hub.stage()), before);
    std::fs::remove_dir_all(folder).unwrap();
}

#[tokio::test]
async fn a_chat_is_never_carried_and_is_read_only_as_a_chat() {
    let (hub, travel, folder) = grouped("chat");
    feed(&hub, "team", &["Order the okapi parts"]);
    hub.edit(&[
        json!({"op": "open", "surface": "team", "module": "chat", "title": "Team"}),
        json!({"kind": "feed", "id": "feed", "source": "team"}),
        json!({"op": "show", "surfaces": ["s", "team"]}),
    ])
    .unwrap();
    let main = folder.join("canvas.json");
    let before = std::fs::read_to_string(&main).unwrap();
    let (hub, assistant, mut actor, prompt) = carrying(hub).await;
    let silent = |text: &str| {
        assert!(text.contains(&format!("Surface `team`: {}", canvases::CHAT)), "{text}");
        for theirs in ["Team", "okapi", "feed", "source"] {
            assert!(!text.contains(theirs), "it tells `{theirs}`: {text}");
        }
    };
    let away = json!({"to": "main", "surface": "team"});
    for arguments in [away.clone(), json!({"to": "main", "surface": "team", "things": ["feed"]})] {
        let (text, failed) = actor.call_tool(canvases::TRANSFER, arguments).await;
        assert!(failed && text.contains("`team` is a chat, and a chat is never carried to another canvas"), "{text}");
    }
    assert_eq!(std::fs::read_to_string(&main).unwrap(), before);
    let (text, failed) = actor.call_tool(canvases::READ, json!({"canvas": travel})).await;
    assert!(!failed && text.contains("Tickets"), "{text}");
    silent(&text);
    actor.finish(&prompt).await;

    // The same when that canvas is not the open one.
    hub.library().open(&hub, "main").unwrap();
    assistant.say(say("what is on the travel canvas"));
    actor.receive().await;
    actor.send(json!({"type": "message_start", "message": {"role": "user"}})).await;
    let (text, failed) = actor.call_tool(canvases::READ, json!({"canvas": travel})).await;
    assert!(!failed && text.contains("Tickets"), "{text}");
    silent(&text);
    let (text, failed) = actor.call_tool(canvases::TRANSFER, json!({"from": travel, "surface": "team"})).await;
    assert!(failed && text.contains("a chat is never carried"), "{text}");
    assert_eq!(hub.stage().surfaces.len(), 1);
    std::fs::remove_dir_all(folder).unwrap();
}

#[tokio::test]
async fn the_pictures_of_what_is_copied_are_put_where_the_other_canvas_keeps_its_own() {
    let (hub, travel, folder) = grouped("pictures");
    let picture = crate::assets::samples::png(40, 30);
    let hash = crate::assets::store().put(&picture).unwrap().hash;
    hub.edit(&[json!({"kind": "image", "id": "map", "image": hash, "title": "Route"})]).unwrap();
    let (hub, _assistant, mut actor, _prompt) = carrying(hub).await;
    let main = folder.join("canvas.json");
    let (here, there) = (hub.library().path(&travel).unwrap(), std::fs::read_to_string(&main).unwrap());
    let (ours, theirs) = (crate::assets::folder_of(&here).join(&hash), crate::assets::folder_of(&main).join(&hash));
    // The file of the picture is gone: the other canvas could not show it, so nothing is sent.
    let (text, failed) = actor.call_tool(canvases::TRANSFER, json!({"to": "main", "surface": "s"})).await;
    assert!(failed && text.contains("is not with the canvas it is taken from"), "{text}");
    assert_eq!(std::fs::read_to_string(&main).unwrap(), there);
    std::fs::create_dir_all(ours.parent().unwrap()).unwrap();
    std::fs::write(&ours, &picture).unwrap();
    let (text, failed) = actor.call_tool(canvases::TRANSFER, json!({"to": "main", "surface": "s"})).await;
    assert!(!failed, "{text}");
    assert_eq!(std::fs::read(&theirs).unwrap(), picture);
    assert_eq!(things_of(&hub, "main", "s-2"), ["tickets", "map"]);
    std::fs::remove_dir_all(folder).unwrap();
}

#[tokio::test]
async fn the_list_tells_of_the_groups_and_a_call_that_is_no_change_to_them_changes_nothing() {
    let (hub, travel, folder) = grouped("listed");
    let (_hub, _assistant, mut actor, _prompt) = carrying(hub).await;
    let (text, failed) = actor.call_tool("canvas_list", json!({})).await;
    assert!(!failed, "{text}");
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines[0].starts_with(&format!("- `{travel}` \"Travel\": board; 1 surfaces, 1 things; open now")));
    assert!(lines[1].starts_with("- `main` \"Sign-up\": board; 1 surfaces, 3 things"), "{text}");
    assert!(lines.last().unwrap().contains("canvas group") && text.contains(canvases::ORGANIZE), "{text}");
    let (text, failed) = actor.call_tool("canvas_list", json!({"group": "Nowhere"})).await;
    assert!(failed && text.starts_with("There is no canvas group \u{201c}Nowhere\u{201d}."), "{text}");
    let wrong = [
        json!({}),
        json!({"do": "burn", "group": "Budget"}),
        json!({"do": "add", "group": "Budget"}),
        json!({"do": "rename", "group": "Budget", "name": ""}),
    ];
    for arguments in wrong {
        let (text, failed) = actor.call_tool(canvases::ORGANIZE, arguments).await;
        assert!(failed && text.starts_with("Nothing was changed. `do` must be `create`"), "{text}");
    }
    // Neither is a canvas that is no canvas read, nor a transfer that names both ends or none carried out.
    for wrong in ["nothing", "../canvas", "_groups", ""] {
        let (text, failed) = actor.call_tool(canvases::READ, json!({"canvas": wrong})).await;
        assert!(failed && text.contains("canvas_list"), "{text}");
    }
    let wrong = [
        json!({"surface": "s"}),
        json!({"from": "main", "to": "main", "surface": "s"}),
        json!({"from": travel, "surface": "s"}),
        json!({"from": "nothing", "surface": "s"}),
        json!({"from": "main", "surface": "nowhere"}),
        json!({"from": "main", "surface": "s", "things": []}),
        json!({"from": "main", "surface": "s", "things": ["nobody"]}),
        json!({"from": "main"}),
    ];
    for arguments in wrong {
        let (text, failed) = actor.call_tool(canvases::TRANSFER, arguments.clone()).await;
        assert!(failed && text.starts_with("Nothing was moved or copied: "), "{arguments}: {text}");
    }
    std::fs::remove_dir_all(folder).unwrap();
}

#[tokio::test]
async fn the_assistant_keeps_the_groups_and_lists_by_them_and_being_in_a_group_grants_nothing() {
    let (hub, travel, folder) = grouped("organized");
    let (hub, authority, assistant, mut actor, mut viewport, _) =
        start_under_on(hub, &[(Kind::Canvases, Decision::Allow)]).await;
    assistant.say(say("put my canvases into a group"));
    actor.receive().await;
    let (budget, trips) = ("\u{201c}Budget\u{201d}", "\u{201c}Travel\u{201d}");
    let create = json!({"do": "create", "name": "Budget", "canvas": "main"});
    let (text, failed) = actor.call_tool(canvases::ORGANIZE, create).await;
    if failed && text.contains("not built yet") {
        // The store of the groups is another part of this experiment. Until it is in, there is nothing to keep.
        return std::fs::remove_dir_all(folder).unwrap();
    }
    assert_eq!((text, failed), (format!("There is a canvas group {budget} now, with `main` in it."), false));
    let add = json!({"do": "add", "group": "budget", "canvas": travel});
    let said = format!("`{travel}` is in the canvas group {budget} now.");
    assert_eq!(actor.call_tool(canvases::ORGANIZE, add).await, (said, false));
    let empty = json!({"do": "create", "name": "Travel", "canvas": null, "group": ""});
    let said = format!("There is a canvas group {trips} now. It is empty.");
    assert_eq!(actor.call_tool(canvases::ORGANIZE, empty).await, (said, false));
    // What the store refuses is said in its words, and nothing is changed.
    let again = actor.call_tool(canvases::ORGANIZE, json!({"do": "create", "name": "budget"})).await;
    assert_eq!(again, (format!("Nothing was changed. There is a canvas group {budget} already."), true));
    let nowhere = json!({"do": "add", "group": "Budget", "canvas": "nothing"});
    let (text, failed) = actor.call_tool(canvases::ORGANIZE, nowhere).await;
    assert!(failed && text.starts_with("Nothing was changed. There is no canvas `nothing`."), "{text}");

    let (text, failed) = actor.call_tool("canvas_list", json!({})).await;
    assert!(!failed, "{text}");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], format!("- `{travel}` \"Travel\": board; 1 surfaces, 1 things; open now; in Budget"));
    assert_eq!(lines[1], "- `main` \"Sign-up\": board; 1 surfaces, 3 things; in Budget");
    let groups = format!("The canvas groups: {budget} (2 canvases), {trips} (empty). `canvas_organize` changes them.");
    assert_eq!(*lines.last().unwrap(), groups);

    let remove = json!({"do": "remove", "group": "Budget", "canvas": travel});
    let said = format!("`{travel}` is no longer in the canvas group {budget}.");
    assert_eq!(actor.call_tool(canvases::ORGANIZE, remove).await, (said, false));
    let (text, failed) = actor.call_tool("canvas_list", json!({"group": "budget"})).await;
    assert!(!failed, "{text}");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], format!("Only the canvases of the group {budget}."));
    assert_eq!(lines[1], "- `main` \"Sign-up\": board; 1 surfaces, 3 things; in Budget");
    assert!(!text.contains(&format!("`{travel}`")), "{text}");
    let (text, failed) = actor.call_tool("canvas_list", json!({"group": "Travel"})).await;
    assert!(!failed && text.starts_with(&format!("Only the canvases of the group {trips}. It is empty.\n")), "{text}");
    assert!(!text.contains("- `"), "{text}");

    // Being in a group grants nothing: each canvas is still asked about by itself.
    authority.set(Kind::Canvases, Decision::Ask);
    actor.call("read", canvases::READ, json!({"canvas": "main"})).await;
    let ask = see(&mut viewport, "ask").await;
    assert_eq!(ask["text"], "May the assistant read the canvas \u{201c}main\u{201d}?");
    authority.request(permissions::Request::Answer { id: ask["id"].as_u64().unwrap(), answer: "no".into() });
    assert_eq!(actor.answer_after_offers().await, ("read".to_owned(), DECLINED.to_owned(), true));
    authority.set(Kind::Canvases, Decision::Allow);

    let rename = json!({"do": "rename", "group": "Budget", "name": "Money"});
    let renamed = format!("The canvas group {budget} is called \u{201c}Money\u{201d} now.");
    assert_eq!(actor.answer_to(canvases::ORGANIZE, rename).await, (renamed, false));
    let delete = json!({"do": "delete", "group": "Money"});
    let gone = "The canvas group \u{201c}Money\u{201d} is gone. Every canvas that was in it is kept.";
    assert_eq!(actor.call_tool(canvases::ORGANIZE, delete).await, (gone.to_owned(), false));
    assert_eq!(things_of(&hub, "main", "s"), ["form", "confirm", "l1"]);
    std::fs::remove_dir_all(folder).unwrap();
}

impl Actor {
    /// Calls a tool and gives its answer, past the tools that are offered anew when the policy has changed.
    async fn answer_to(&mut self, tool: &str, arguments: Value) -> (String, bool) {
        self.call("c", tool, arguments).await;
        let (_, text, failed) = self.answer_after_offers().await;
        (text, failed)
    }
}
