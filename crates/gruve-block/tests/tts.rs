mod common;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, mpsc, atomic::{AtomicBool, AtomicU64, Ordering}};
use std::thread;
use std::time::Duration;
use serde_json::{Value, json};

static SEQ: AtomicU64 = AtomicU64::new(0);
struct World {
    child: Child,
    lines: mpsc::Receiver<String>,
    root: std::path::PathBuf,
    stop: Arc<AtomicBool>,
    threads: Vec<thread::JoinHandle<()>>,
    commands: Arc<Mutex<Vec<String>>>,
    result: Arc<Mutex<Value>>,
    /// The local daemon accepts connections but never answers.
    stall: Arc<AtomicBool>,
}
impl World {
    fn new(result: Value, local: Option<&str>, absent: bool) -> Self {
        let result = Arc::new(Mutex::new(result));
        let stall = Arc::new(AtomicBool::new(false));
        let root = std::env::temp_dir().join(format!("gruve-tts-test-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&root).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let commands = Arc::new(Mutex::new(Vec::new()));
        let mut threads = Vec::new();
        if !absent {
            let listener = UnixListener::bind(root.join("control.sock")).unwrap();
            listener.set_nonblocking(true).unwrap();
            let stop = stop.clone(); let commands = commands.clone(); let result = result.clone();
            threads.push(thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    if let Ok((mut stream, _)) = listener.accept() {
                        stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
                        let mut line = String::new();
                        BufReader::new(stream.try_clone().unwrap()).read_line(&mut line).unwrap();
                        let command = serde_json::from_str::<Value>(&line).unwrap()["command"].as_str().unwrap().to_owned();
                        commands.lock().unwrap().push(command.clone());
                        let response = json!({"ok":true,"result":*result.lock().unwrap()});
                        writeln!(stream, "{response}").unwrap();
                    } else { thread::sleep(Duration::from_millis(2)); }
                }
            }));
        }
        if let Some(local) = local {
            let listener = UnixListener::bind(root.join("tts.sock")).unwrap();
            listener.set_nonblocking(true).unwrap();
            let local = local.to_owned(); let stop = stop.clone(); let stall = stall.clone(); let commands = commands.clone();
            threads.push(thread::spawn(move || {
                let mut held = Vec::new();
                while !stop.load(Ordering::Relaxed) {
                    if let Ok((mut stream, _)) = listener.accept() {
                        if stall.load(Ordering::Relaxed) { held.push(stream); continue; }
                        let mut line = String::new();
                        BufReader::new(stream.try_clone().unwrap()).read_line(&mut line).unwrap();
                        commands.lock().unwrap().push(line.trim().to_owned());
                        stream.write_all(local.as_bytes()).unwrap();
                    } else { thread::sleep(Duration::from_millis(2)); }
                }
            }));
        }
        let mut child = Command::new(env!("CARGO_BIN_EXE_gruve-block"))
            .arg("--tts").arg("--voice-runtime").arg(&root).arg("--tts-control").arg(root.join("tts.sock"))
            .env("GRUVE_BLOCK_TIMESCALE", "0.02").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let (send, lines) = mpsc::channel();
        threads.push(thread::spawn(move || {
            for line in output.lines().map_while(Result::ok) { let _ = send.send(line); }
        }));
        Self { child, lines, root, stop, threads, commands, result, stall }
    }
    fn frame(&mut self) -> Value {
        // Longer than three polls with their timeouts, so a missing frame fails instead of hanging.
        let line = self.lines.recv_timeout(Duration::from_secs(10)).expect("no new frame");
        serde_json::from_str(&line).unwrap()
    }
    fn click(&mut self, button: i32, instance: &str) {
        writeln!(self.child.stdin.as_mut().unwrap(), "{}", json!({"button":button,"instance":instance})).unwrap();
    }
}
impl Drop for World {
    fn drop(&mut self) {
        let _ = self.child.kill(); let _ = self.child.wait();
        self.stop.store(true, Ordering::Relaxed);
        for handle in self.threads.drain(..) { handle.join().unwrap(); }
        std::fs::remove_dir_all(&self.root).unwrap();
    }
}
fn text(frame: &Value) -> String { common::strip_pango(frame["full_text"].as_str().unwrap()) }
fn result(choice: &str, phase: Value, error: Value) -> Value { json!({"choice":choice,"xai_phase":phase,"error":error}) }
const IDLE: &str = "speaking=false\nqueue_depth=0\n";

#[test]
fn provider_voice_clicks_and_hold_are_read_only() {
    for (choice, provider, voice) in [
        ("xai:kepler", "xAI", "kepler"),
        ("local:af_aoede", "Kokoro", "af_aoede"),
        ("local:phonon-31m", "Phonon", "31M EN"),
        ("local:phonon-31m-alt", "Kokoro", "phonon-31m-alt"),
    ] {
        let mut world = World::new(result(choice, Value::Null, Value::Null), Some(IDLE), false);
        let collapsed = world.frame();
        assert_eq!(text(&collapsed), format!("◯ {provider}"));
        for button in [1,2,4,5] { world.click(button, collapsed["instance"].as_str().unwrap()); }
        world.click(3, collapsed["instance"].as_str().unwrap());
        let expanded = world.frame(); assert_eq!(text(&expanded), format!("◯ {provider} · {voice}"));
        world.click(3, collapsed["instance"].as_str().unwrap()); // stale click cannot collapse
        world.click(3, expanded["instance"].as_str().unwrap());
        let closed = world.frame(); assert_eq!(text(&closed), format!("◯ {provider}"));
        world.click(3, closed["instance"].as_str().unwrap());
        assert!(text(&world.frame()).contains(voice));
        assert_eq!(text(&world.frame()), format!("◯ {provider}")); // hold expires
        assert_eq!(*world.commands.lock().unwrap(), vec!["indicator", "/status"]);
    }
}
#[test]
fn activity_glyphs_colors_and_notices() {
    let cases = [
        (result("xai:kepler", Value::Null, Value::Null), Some(IDLE), false, "◯", "#458588", ""),
        (result("xai:kepler", Value::Null, Value::Null), None, false, "◯", "#d79921", "local tts offline"),
        (result("local:af_aoede", Value::Null, Value::Null), None, false, "◯", "#cc241d", "local tts offline"),
        (result("xai:kepler", json!("synthesizing"), Value::Null), Some(IDLE), false, "◉", "#689d6a", ""),
        (result("xai:kepler", json!("playing"), json!("old failure")), Some(IDLE), false, "●", "#98971a", "speaking"),
        (result("local:af_aoede", Value::Null, Value::Null), Some("speaking=true\nqueue_depth=2\n"), false, "●", "#98971a", "speaking"),
        (result("local:af_aoede", Value::Null, Value::Null), Some("speaking=false\nqueue_depth=2\n"), false, "◉", "#a89984", "queued"),
        (result("local:phonon-31m", Value::Null, Value::Null), Some("speaking=true\nqueue_depth=2\n"), false, "●", "#98971a", "Phonon · 31M EN speaking"),
        (result("local:phonon-31m", Value::Null, Value::Null), Some("speaking=false\nqueue_depth=2\n"), false, "◉", "#a89984", "Phonon · 31M EN queued"),
        (result("local:phonon-31m", Value::Null, Value::Null), None, false, "◯", "#cc241d", "Phonon · 31M EN local tts offline"),
        (result("xai:kepler", Value::Null, json!("synthesis failed")), Some(IDLE), false, "◯", "#cc241d", "synthesis failed"),
        (result("xai:kepler", json!("invalid"), Value::Null), Some(IDLE), false, "?", "#d65d0e", ""),
        (result("xai:kepler", Value::Null, Value::Null), None, true, "◌", "#a89984", ""),
    ];
    for (result, local, absent, glyph, color, notice) in cases {
        let mut world = World::new(result, local, absent);
        let frame = world.frame(); assert!(text(&frame).starts_with(glyph));
        assert!(frame["full_text"].as_str().unwrap().contains(color), "{frame}");
        world.click(3, frame["instance"].as_str().unwrap());
        assert!(text(&world.frame()).contains(notice));
    }
}
#[test]
fn unknown_voice_is_not_labelled_as_a_provider() {
    for (choice, absent, label) in [("xai:kepler", true, "◌ TTS"), ("nonsense", false, "? TTS")] {
        let mut world = World::new(result(choice, Value::Null, Value::Null), None, absent);
        let frame = world.frame();
        assert_eq!(text(&frame), label);
        world.click(3, frame["instance"].as_str().unwrap());
        assert_eq!(text(&world.frame()), label);
    }
}
#[test]
fn stalled_local_daemon_does_not_hide_or_freeze_state() {
    let mut world = World::new(result("local:af_aoede", Value::Null, Value::Null), Some("speaking=true\nqueue_depth=0\n"), false);
    assert_eq!(text(&world.frame()), "● Kokoro");
    world.stall.store(true, Ordering::Relaxed);
    // The last activity is kept briefly, then shown as unknown.
    assert_eq!(text(&world.frame()), "? Kokoro");
    // What the dispatcher reports still arrives.
    *world.result.lock().unwrap() = result("xai:kepler", json!("synthesizing"), Value::Null);
    assert_eq!(text(&world.frame()), "◉ xAI");
    *world.result.lock().unwrap() = result("xai:kepler", Value::Null, json!("synthesis failed"));
    let failed = world.frame();
    assert_eq!(text(&failed), "◯ xAI");
    assert!(failed["full_text"].as_str().unwrap().contains("#cc241d"));
}
#[test]
fn exits_when_stdin_is_not_a_pipe() {
    let root = std::env::temp_dir().join(format!("gruve-tts-test-{}-eof", std::process::id()));
    let mut child = Command::new(env!("CARGO_BIN_EXE_gruve-block"))
        .arg("--tts").arg("--voice-runtime").arg(&root).arg("--tts-control").arg(root.join("tts.sock"))
        .stdin(Stdio::null()).stdout(Stdio::null()).spawn().unwrap();
    for _ in 0..200 {
        if let Some(status) = child.try_wait().unwrap() { assert!(status.success()); return; }
        thread::sleep(Duration::from_millis(10));
    }
    let _ = child.kill(); let _ = child.wait();
    panic!("kept running after end of input");
}
