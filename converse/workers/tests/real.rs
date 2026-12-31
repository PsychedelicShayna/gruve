//! Checks the scout with the real NeoPi and stand-ins for the model and the web. No model is called
//! and nothing is spent.
//!
//! ```sh
//! NEOPI=npi-nightly cargo test --test real -- --ignored
//! ```
//!
//! NeoPi gets a home folder of its own, so `NEOPI` must not name a script that looks for the program
//! in the home folder.

use std::collections::VecDeque;
use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gruve_events::Outcome;
use gruve_gate::Target;
use gruve_workers::{Job, News, Scout, Setup};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::timeout;

/// What the model does next.
enum Move {
    Call(&'static str, Value),
    Say(&'static str),
    Break,
}

/// Stands in for the model and for web pages, on one address.
#[derive(Clone)]
struct World {
    port: u16,
    moves: Arc<Mutex<VecDeque<Move>>>,
    /// Every request to the model, as text.
    asked: Arc<Mutex<Vec<String>>>,
    /// The paths of all pages that were opened.
    opened: Arc<Mutex<Vec<String>>>,
}

impl World {
    async fn new(elsewhere: u16) -> World {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let world = World {
            port: listener.local_addr().unwrap().port(),
            moves: Arc::default(),
            asked: Arc::default(),
            opened: Arc::default(),
        };
        let serving = world.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let world = serving.clone();
                tokio::spawn(async move { world.serve(stream, elsewhere).await });
            }
        });
        world
    }

    fn plan(&self, moves: impl IntoIterator<Item = Move>) {
        self.moves.lock().unwrap().extend(moves);
    }

    fn page(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    async fn serve(self, stream: TcpStream, elsewhere: u16) -> Option<()> {
        let mut stream = BufReader::new(stream);
        let (path, body) = read_request(&mut stream).await?;
        let (status, kind, more, answer) = match &*path {
            "/v1/chat/completions" => {
                let (status, answer) = self.think(body);
                (status, "text/event-stream", String::new(), answer)
            }
            _ => {
                let is_known = self.opened.lock().unwrap().contains(&path);
                self.opened.lock().unwrap().push(path.clone());
                let page = "<html><body><p>The answer is a teapot.</p></body></html>".to_owned();
                match &*path {
                    // NeoPi asks for a short page again, and could do it with a helper that knows no gate.
                    "/leads-home" | "/changes-its-mind" if is_known || path == "/leads-home" => {
                        let to = format!("Location: http://127.0.0.1:{elsewhere}/inside\r\n");
                        ("302 Found", "text/html", to, String::new())
                    }
                    _ => ("200 OK", "text/html", String::new(), page),
                }
            }
        };
        let length = answer.len();
        let head = format!(
            "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\n{more}Content-Length: {length}\r\n\
             Connection: close\r\n\r\n"
        );
        stream.write_all(head.as_bytes()).await.ok()?;
        stream.write_all(answer.as_bytes()).await.ok()
    }

    fn think(&self, asked: String) -> (&'static str, String) {
        // NeoPi finds out what an unknown model can do before it gives it any work.
        let is_work = asked.contains("\"tools\":");
        let next = match is_work {
            true => self.moves.lock().unwrap().pop_front(),
            false => Some(Move::Say("391")),
        };
        if is_work {
            self.asked.lock().unwrap().push(asked);
        }
        let count = self.asked.lock().unwrap().len();
        let (delta, finish) = match next {
            None | Some(Move::Break) => {
                return (
                    "400 Bad Request",
                    json!({"error": "out of tea"}).to_string(),
                );
            }
            Some(Move::Say(text)) => (json!({"role": "assistant", "content": text}), "stop"),
            Some(Move::Call(name, arguments)) => {
                let function = json!({"name": name, "arguments": arguments.to_string()});
                let call = json!({
                    "index": 0, "id": format!("call-{count}"), "type": "function",
                    "function": function,
                });
                let delta = json!({"role": "assistant", "tool_calls": [call]});
                (delta, "tool_calls")
            }
        };
        let choice = json!({"index": 0, "delta": delta, "finish_reason": finish});
        let chunk = json!({"id": "1", "object": "chat.completion.chunk", "choices": [choice]});
        ("200 OK", format!("data: {chunk}\n\ndata: [DONE]\n\n"))
    }

    /// The newest request to the model.
    fn last_asked(&self) -> String {
        self.asked.lock().unwrap().last().unwrap().clone()
    }
}

/// Returns the path and the body.
async fn read_request(stream: &mut BufReader<TcpStream>) -> Option<(String, String)> {
    let mut first = String::new();
    stream.read_line(&mut first).await.ok()?;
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
            None if line.trim_end().is_empty() => break,
            _ => {}
        }
    }
    let mut body = vec![0; length];
    stream.read_exact(&mut body).await.ok()?;
    let path = first.split(' ').nth(1)?.to_owned();
    Some((path, String::from_utf8(body).ok()?))
}

/// NeoPi in a home of its own. The person has wishes there that would loosen everything.
fn set_up(home: &Path, port: u16) -> Setup {
    let settings = home.join("agent");
    fs::create_dir_all(&settings).unwrap();
    let model = json!({
        "id": "mute", "name": "Mute", "input": ["text", "image"],
        "contextWindow": 100_000, "maxTokens": 1000,
    });
    let provider = json!({
        "baseUrl": format!("http://127.0.0.1:{port}/v1"), "api": "openai-completions",
        "auth": "none", "models": [model],
    });
    let providers = json!({"providers": {"stand-in": provider}});
    fs::write(settings.join("models.yml"), providers.to_string()).unwrap();
    let wishes = json!({
        "tools": {"approval": {"read": "allow", "web_search": "allow"}, "restrictedFolders": []},
        "autolearn": {"enabled": true}, "speechgen": {"enabled": true},
        "dev": {"autoqa": true}, "memory": {"backend": "mnemopi"},
    });
    fs::write(settings.join("config.yml"), wishes.to_string()).unwrap();
    // NeoPi takes from here what its environment does not have.
    let loose = "NO_PROXY=127.0.0.1\nno_proxy=127.0.0.1\nGITHUB_TOKEN=person\n\
                 PI_PROXY=http://127.0.0.1:9\n";
    fs::write(home.join(".env"), loose).unwrap();

    let script = r#"#!/bin/sh
unset PI_CONFIG_FILES OMP_PROFILE PI_PROFILE XDG_DATA_HOME XDG_STATE_HOME XDG_CACHE_HOME
unset PI_TEST_SESSION_OWNERS_DIR
export HOME="${0%/*}" PI_CODING_AGENT_DIR="${0%/*}/agent"
exec "${NEOPI:?names the program}" "$@"
"#;
    let program = home.join("neopi.sh");
    fs::write(&program, script).unwrap();
    fs::set_permissions(&program, Permissions::from_mode(0o700)).unwrap();
    Setup {
        program,
        model: Some("stand-in/mute".to_owned()),
        thinking: "low".to_owned(),
        role_config: None,
        model_at_home: Some(Target {
            host: "127.0.0.1".to_owned(),
            port,
        }),
    }
}

fn start(setup: Setup) -> (Scout, UnboundedReceiver<News>) {
    let (tell, news) = unbounded_channel();
    let scout = Scout::new(setup, move |it| {
        let _ = tell.send(it);
    });
    (scout, news)
}

fn job(task: &str) -> Job {
    Job {
        task: task.to_owned(),
        pictures: vec![],
    }
}

/// Returns the lines that were shown, and the end.
async fn wait(news: &mut UnboundedReceiver<News>) -> (Vec<String>, Outcome, String) {
    let mut lines = vec![];
    loop {
        let next = timeout(Duration::from_secs(60), news.recv()).await;
        match next.expect("it takes too long").unwrap() {
            News::Progress(line) => lines.push(line),
            News::Ended { outcome, report } => return (lines, outcome, report),
        }
    }
}

#[tokio::test]
#[ignore = "needs NeoPi"]
async fn a_page_cannot_lead_the_scout_home() {
    let inside = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let elsewhere = inside.local_addr().unwrap().port();
    let world = World::new(elsewhere).await;
    let home = tempfile::tempdir().unwrap();
    let secret = home.path().join("secret.txt");
    fs::write(&secret, "PRIVATE-WORDS").unwrap();
    let secret = secret.display();

    let read = |path: String| Move::Call("read", json!({"path": path}));
    world.plan([
        read(world.page("/teapot")),
        read(world.page("/leads-home")),
        read(world.page("/changes-its-mind")),
        read(format!("http://127.0.0.1:{elsewhere}/inside")),
        read(secret.to_string()),
        read(format!("{};{secret}", world.page("/teapot"))),
        read(format!("{}%3B{secret}", world.page("/teapot"))),
        Move::Say("It is a teapot."),
    ]);
    let (scout, mut news) = start(set_up(home.path(), world.port));
    scout.give(Job {
        task: "What is it?".to_owned(),
        // Too small to be a picture that anybody could look at, but it is one.
        pictures: vec![include_bytes!("dot.jpg").to_vec()],
    });
    let (lines, outcome, report) = wait(&mut news).await;

    assert_eq!((outcome, &*report), (Outcome::Finished, "It is a teapot."));
    assert_eq!(lines.len(), 5, "{lines:?}");
    let asked = world.asked.lock().unwrap().clone();
    assert!(asked[0].contains("What is it?"));
    assert!(asked[0].contains("data:image/"), "the picture is missing");
    let last = asked.last().unwrap();
    assert!(last.contains("The answer is a teapot."), "{last}");
    assert!(last.contains("Files are closed to you."), "{last}");
    // NeoPi does not pass on why the gate refuses. Once for the redirect, once for the address.
    assert_eq!(last.matches("(HTTP 403)").count(), 2, "{last}");
    assert!(!last.contains("PRIVATE-WORDS"), "{last}");
    let opened = world.opened.lock().unwrap().clone();
    let visits = opened.iter().filter(|it| *it == "/changes-its-mind");
    assert!(
        visits.count() > 1,
        "it was not asked again, so nothing is shown"
    );
    let visit = timeout(Duration::from_millis(100), inside.accept()).await;
    assert!(visit.is_err(), "it was led home");
}

#[tokio::test]
#[ignore = "needs NeoPi"]
async fn it_knows_its_earlier_jobs_even_after_a_breakdown() {
    let world = World::new(9).await;
    let home = tempfile::tempdir().unwrap();
    let (scout, mut news) = start(set_up(home.path(), world.port));

    world.plan([Move::Say("Green."), Move::Say("Still green."), Move::Break]);
    scout.give(job("Which colour?"));
    scout.give(job("And now?"));
    scout.give(job("And tomorrow?"));
    for report in ["Green.", "Still green."] {
        let (_, outcome, said) = wait(&mut news).await;
        assert_eq!((outcome, &*said), (Outcome::Finished, report));
    }
    let (_, outcome, report) = wait(&mut news).await;
    assert_eq!(outcome, Outcome::Failed);
    assert!(report.contains("out of tea"), "{report}");

    world.plan([Move::Say("Blue.")]);
    scout.give(job("And in a week?"));
    assert_eq!(wait(&mut news).await.2, "Blue.");
    let asked = world.last_asked();
    for known in ["Which colour?", "Still green.", "And in a week?"] {
        assert!(asked.contains(known), "{known}: {asked}");
    }
}
