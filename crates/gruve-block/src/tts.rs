//! Read-only TTS indicator. Speech-control commands are deliberately absent.
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use bnuuy_rustblocks::{click, i3bar, platform};
use bnuuy_rustblocks::text::sanitize_ascii;
use serde_json::Value;
use crate::view;

pub fn runtime(name: &str) -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("/tmp/{name}-{}", unsafe { libc::getuid() })))
        .join(name)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider { Xai, Kokoro, Phonon }
impl Provider {
    pub fn name(self) -> &'static str {
        match self { Self::Xai => "xAI", Self::Kokoro => "Kokoro", Self::Phonon => "Phonon" }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity { Offline, Unknown, Idle, IdleWarned, Queued, Synthesizing, Playing, Busy, Error }
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    pub provider: Provider,
    pub voice: String,
    pub activity: Activity,
    pub notice: String,
}
impl State {
    fn unavailable(activity: Activity) -> Self {
        Self { provider: Provider::Xai, voice: String::new(), activity, notice: String::new() }
    }
}

fn connect(path: &Path) -> io::Result<UnixStream> {
    let stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(Duration::from_millis(300)))?;
    stream.set_write_timeout(Some(Duration::from_millis(300)))?;
    Ok(stream)
}
fn request(path: &Path, command: &str) -> io::Result<Value> {
    let mut stream = connect(path)?;
    writeln!(stream, "{{\"command\":\"{command}\"}}")?;
    let mut line = String::new();
    BufReader::new(stream).take(65536).read_line(&mut line)?;
    serde_json::from_str(&line).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

fn decode(value: &Value, legacy: bool, local: Option<&str>) -> State {
    let unknown = || State::unavailable(Activity::Unknown);
    let Some((prefix, voice)) = value.get("choice").and_then(Value::as_str).and_then(|s| s.split_once(':')) else { return unknown(); };
    let (provider, voice) = match (prefix, voice) {
        ("xai", voice) => (Provider::Xai, voice),
        ("local", "phonon-31m") => (Provider::Phonon, "31M EN"),
        ("local", voice) => (Provider::Kokoro, voice),
        _ => return unknown(),
    };
    if voice.is_empty() { return unknown(); }
    let mut state = State { provider, voice: sanitize_ascii(voice), activity: Activity::Unknown, notice: String::new() };
    let phase = match value.get("xai_phase") {
        Some(Value::Null) => None,
        Some(Value::String(s)) if s == "playing" || s == "synthesizing" => Some(s.as_str()),
        None if legacy => None,
        _ => return state,
    };
    let busy = if legacy { match value.get("xai_busy").and_then(Value::as_bool) { Some(b) => b, None => return state } } else { false };
    let error = match value.get("error") { Some(Value::Null) => None, Some(Value::String(s)) => Some(s), _ => return state };
    let mut speaking = false;
    let mut queued = 0;
    if let Some(local) = local {
        let fields: std::collections::HashMap<_, _> = local.lines().filter_map(|s| s.split_once('=')).collect();
        speaking = match fields.get("speaking").copied() { Some("true") => true, Some("false") => false, _ => return state };
        queued = match fields.get("queue_depth").and_then(|s| s.parse::<usize>().ok()) { Some(n) => n, None => return state };
    }
    state.activity = if phase == Some("playing") || speaking { Activity::Playing }
        else if phase == Some("synthesizing") { Activity::Synthesizing }
        else if queued > 0 { Activity::Queued }
        else if busy { Activity::Busy }
        else if error.is_some() { Activity::Error }
        else if local.is_none() { if provider == Provider::Xai { Activity::IdleWarned } else { Activity::Error } }
        else { Activity::Idle };
    state.notice = match state.activity {
        Activity::Playing => "speaking".into(),
        Activity::Queued => "queued".into(),
        Activity::Busy => "busy".into(),
        Activity::Error if error.is_some() => sanitize_ascii(error.unwrap()),
        Activity::Error | Activity::IdleWarned => "local tts offline".into(),
        _ => String::new(),
    };
    state
}

fn sample(runtime: &Path, local_path: &Path, legacy: &mut bool) -> io::Result<State> {
    let path = runtime.join("control.sock");
    let mut reply = request(&path, if *legacy { "status" } else { "indicator" })?;
    if !*legacy && reply["ok"] == false && reply["error"].as_str().is_some_and(|e| e.starts_with("Unknown command")) {
        *legacy = true;
        reply = request(&path, "status")?;
    }
    if reply["ok"] != true { return Ok(State::unavailable(Activity::Unknown)); }
    let local = if *legacy {
        match &reply["result"]["local"] {
            Value::Null => None,
            Value::Object(fields) if fields.values().all(Value::is_string) => Some(fields.iter().map(|(k,v)| format!("{k}={}\n", v.as_str().unwrap())).collect::<String>()),
            _ => return Ok(State::unavailable(Activity::Unknown)),
        }
    } else {
        match connect(local_path).and_then(|mut stream| {
            stream.write_all(b"/status\n")?;
            let mut text = String::new();
            stream.take(65536).read_to_string(&mut text)?;
            Ok(text)
        }) {
            Ok(text) => Some(text),
            Err(e) if matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) => return Err(e),
            Err(_) => None,
        }
    };
    Ok(decode(&reply["result"], *legacy, local.as_deref()))
}

pub fn run(runtime: &Path, local_path: &Path) -> io::Result<()> {
    let once = std::env::var("BLOCK_ONCE").is_ok_and(|v| v == "1");
    let scale = std::env::var("GRUVE_BLOCK_TIME_SCALE").ok().and_then(|v| v.parse::<f64>().ok()).filter(|n| n.is_finite() && *n > 0.0).unwrap_or(1.0);
    let hold = Duration::from_secs_f64(6.0 * scale);
    platform::set_nonblocking(libc::STDIN_FILENO)?;
    let mut state = State::unavailable(Activity::Offline);
    let mut legacy = false;
    let mut expander = bnuuy_rustblocks::widget::Expander::new(hold);
    let mut next_poll = Instant::now();
    let mut generation = 0;
    let mut last_sem = None;
    let mut last_line = String::new();
    let mut input = Vec::new();
    loop {
        if Instant::now() >= next_poll {
            match sample(runtime, local_path, &mut legacy) {
                Ok(new) => state = new,
                Err(e) if matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) => {},
                Err(e) => {
                    state.activity = if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused) { Activity::Offline } else { Activity::Unknown };
                    state.notice.clear();
                }
            }
            next_poll = Instant::now() + Duration::from_secs(if legacy { 2 } else { 1 });
        }
        let open = expander.remaining(Instant::now()).is_some();
        let sem = (open, state.activity, state.provider);
        if last_sem != Some(sem) { generation += 1; last_sem = Some(sem); }
        let row = view::build_tts_row(&state, open);
        let mut block = i3bar::Block::pango(row.markup());
        block.instance = Some(crate::instance_token(generation));
        if !open { block.min_width = Some(i3bar::MinWidth::Text("◯ Kokoro".into())); }
        let line = block.to_json_line();
        if line != last_line { i3bar::emit(&block)?; last_line = line; }
        if once { return Ok(()); }
        let now = Instant::now();
        let deadline = expander.remaining(now).map_or(next_poll, |remaining| (now + remaining).min(next_poll));
        let mut fds = [libc::pollfd { fd: libc::STDIN_FILENO, events: libc::POLLIN, revents: 0 }];
        platform::poll(&mut fds, Some(deadline.saturating_duration_since(Instant::now())))?;
        if fds[0].revents & libc::POLLIN != 0 {
            let mut bytes = [0u8; 4096];
            let n = unsafe { libc::read(libc::STDIN_FILENO, bytes.as_mut_ptr().cast(), bytes.len()) };
            if n > 0 {
                input.extend_from_slice(&bytes[..n as usize]);
                for line in crate::take_lines(&mut input) {
                    if let Ok(text) = std::str::from_utf8(&line) {
                        let event = click::parse_click(text);
                        if event.button == 3 && event.instance.as_deref() == Some(crate::instance_token(generation).as_str()) {
                            if expander.remaining(Instant::now()).is_some() {
                                expander.collapse();
                            } else {
                                expander.expand(Instant::now());
                            }
                        }
                    }
                }
                if input.len() > 4096 { input.clear(); }
            }
        }
        if fds[0].revents & libc::POLLHUP != 0 { return Ok(()); }
    }
}
