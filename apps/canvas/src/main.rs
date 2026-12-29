//! GRUVE Canvas: a viewport a voice assistant can paint on while you talk to it.

mod assets;
mod assistant;
mod embed;
mod feeds;
mod geometry;
mod hub;
mod modules;
mod names;
mod news;
mod path;
mod scene;
mod schema;
mod server;
mod settings;
mod stage;
mod text;
mod viewport;
mod voice;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, bail};
use serde_json::{Value, json};

use assistant::{Assistant, Launch};
use settings::{Settings, Values};
use voice::Voice;

const USAGE: &str = "\
gruve-canvas: a viewport a voice assistant can paint on while you talk to it

usage: gruve-canvas [options]

  --port N             listen on 127.0.0.1:N (default 8790)
  --file PATH          keep the canvas here (default $XDG_DATA_HOME/gruve/canvas.json), its pictures in PATH.assets
  --no-file            do not save anything
  --assistant PROGRAM  NeoPi or OMP (default: the first of npi-nightly, npi, neopi and omp on PATH)
  --no-assistant       start without one; the canvas can still be used by hand
  --model NAME         the assistant's model (default: the one NeoPi is set to)
  --thinking LEVEL     how long it may think before it answers (default low)
  --voice ENGINE       say aloud what the assistant says: `phonon`, or a program and its arguments, or `off`
  --web DIR            serve the viewport's files from DIR, to work on them without rebuilding
  --feed NAME=PROGRAM  an experiment: show the messages that PROGRAM prints as the feed NAME (feeds/README.md)

The page's settings show all of these. What is changed there for the next start is kept in
$XDG_CONFIG_HOME/gruve/canvas-settings.json, and an option given here comes before it for this run.
With --no-file that file is neither read nor written.
";

/// Where the canvas listens when nothing says otherwise.
const DEFAULT_PORT: u16 = 8790;

/// What the command line sets, by the names the settings have. `None` when help was asked for.
fn options(mut args: impl Iterator<Item = String>) -> anyhow::Result<Option<Values>> {
    let mut given = Values::new();
    while let Some(arg) = args.next() {
        let mut value = || args.next().with_context(|| format!("{arg} needs a value"));
        let (key, value) = match arg.as_str() {
            "--port" => ("port", json!(value()?.parse::<u16>().context("--port needs a number")?)),
            "--file" => ("file", json!(value()?)),
            "--no-file" => ("file", Value::Null),
            "--assistant" => ("assistant", json!(value()?)),
            "--no-assistant" => ("assistant", Value::Null),
            "--model" => ("model", json!(value()?)),
            "--thinking" => ("thinking", json!(value()?)),
            "--voice" => ("voice", json!(value()?)),
            "--web" => ("web", json!(value()?)),
            "-h" | "--help" => return Ok(None),
            _ => bail!("unknown option {arg}\n\n{USAGE}"),
        };
        given.insert(key.into(), value);
    }
    Ok(Some(given))
}

/// The engine that says the assistant's words aloud, if one is set. One that the command line names has to be there. A
/// saved one that is gone must not keep the canvas from starting.
fn voice_command(settings: &Settings, given: &Values) -> anyhow::Result<Option<Vec<String>>> {
    let name = settings.get("voice");
    let name = name.as_str().unwrap_or("off");
    if name == "off" {
        return Ok(None);
    }
    match voice::command(name) {
        Ok(command) => Ok(Some(command)),
        Err(problem) if given.contains_key("voice") => Err(problem),
        Err(problem) => {
            eprintln!("The saved voice `{name}` is not used: {problem:#}");
            settings.runs("voice", json!("off"));
            Ok(None)
        }
    }
}

fn default_file() -> Option<PathBuf> {
    Some(data_dir()?.join("gruve/canvas.json"))
}

/// chats (store): a canvas with feeds can come to hold what a version without them cannot open, so it keeps away from
/// the everyday file unless a file was named. It counts as given, so the settings show where the canvas really is.
fn keep_apart(given: &mut Values) {
    let file = data_dir().map(|data| data.join("gruve/canvas-feeds.json"));
    given.entry("file").or_insert_with(|| json!(file));
}

/// Where programs keep their data for this person.
fn data_dir() -> Option<PathBuf> {
    let set = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    set("XDG_DATA_HOME").or_else(|| Some(set("HOME")?.join(".local/share")))
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // chats (store): a feed is no setting. It is given when the canvas starts, and is neither shown nor kept.
    let (sources, arguments) = feeds::arguments(std::env::args().skip(1))?;
    let Some(mut given) = options(arguments.into_iter())? else {
        print!("{USAGE}");
        return Ok(());
    };
    if !sources.is_empty() {
        keep_apart(&mut given);
    }
    let path = |value: Value| value.as_str().map(PathBuf::from);
    // Where the canvas is kept is known before any setting is read: with `--no-file` not even those are.
    let file = given.get("file").map_or_else(default_file, |file| path(file.clone()));
    let kept = file.as_ref().and_then(|_| settings::default_path());
    assets::keep_beside(file.as_deref());
    let hub = Arc::new(hub::Hub::open(file)?);
    let settings = Arc::new(Settings::open(hub.clone(), kept, &given));
    let port = settings.get("port").as_u64().and_then(|port| u16::try_from(port).ok()).unwrap_or(DEFAULT_PORT);
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let listener = match tokio::net::TcpListener::bind(address).await {
        Ok(listener) => listener,
        // A saved port that cannot be had must not keep the canvas from starting: the sheet is where it is changed.
        Err(problem) if !given.contains_key("port") && port != DEFAULT_PORT => {
            eprintln!(
                "The saved port {port} is not used ({problem}). This run listens on {DEFAULT_PORT}; --port N sets another."
            );
            settings.runs("port", json!(DEFAULT_PORT));
            let address = SocketAddr::from((Ipv4Addr::LOCALHOST, DEFAULT_PORT));
            tokio::net::TcpListener::bind(address).await.with_context(|| format!("cannot listen on {address}"))?
        }
        Err(problem) => return Err(problem).with_context(|| format!("cannot listen on {address}")),
    };
    feeds::start(&hub, sources); // chats (store)
    let instructions = assistant::instructions() + &assistant::chat_tools::guide(&hub.feeds()); // chats (tools)
    let launch = path(settings.get("assistant")).map(|program| Launch {
        program,
        model: settings.get("model").as_str().map(str::to_owned),
        thinking: settings.get("thinking").as_str().unwrap_or("low").to_owned(),
        instructions,
    });
    let voice = voice_command(&settings, &given)?.map(|command| Arc::new(Voice::start(hub.clone(), command)));
    let assistant = launch.map(|launch| Assistant::start(hub.clone(), voice.clone(), launch));
    let web = path(settings.get("web"));
    let app = Arc::new(server::App { hub, assistant, voice, web, settings, pages: server::Pages::default() });
    println!("GRUVE Canvas: http://{}", listener.local_addr()?);
    // chats: ending by a signal goes the same way as ctrl-c, so that the programs of the feeds end with the canvas.
    let stop = async {
        use tokio::signal::unix::{SignalKind, signal};
        let (Ok(mut ended), Ok(mut hung)) = (signal(SignalKind::terminate()), signal(SignalKind::hangup())) else {
            let _ = tokio::signal::ctrl_c().await;
            return;
        };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = ended.recv() => {}
            _ = hung.recv() => {}
        }
    };
    // Open viewports keep their connection forever, so stop without waiting for them.
    tokio::select! {
        result = axum::serve(listener, server::router(app)) => result.context("the server stopped"),
        () = stop => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_is_remembered_as_what_was_given() {
        let args = ["--port", "9100", "--no-file", "--voice", "speak --fast", "--thinking", "high"];
        let given = options(args.into_iter().map(str::to_owned)).unwrap().unwrap();
        assert_eq!(
            Value::Object(given),
            json!({"port": 9100, "file": null, "voice": "speak --fast", "thinking": "high"})
        );
        // What was not given is not there, so that what is saved or the default can take its place.
        assert!(options(std::iter::empty()).unwrap().unwrap().is_empty());
        assert!(options(["--port".to_owned(), "many".to_owned()].into_iter()).is_err());
        assert!(options(["--help".to_owned()].into_iter()).unwrap().is_none());
    }

    /// chats (store): the experiment is off unless a feed is named, and then the everyday canvas is not the default.
    #[test]
    fn a_feed_keeps_the_canvas_away_from_the_everyday_file() {
        let args = ["--feed", "team=bun played.js day.jsonl", "--port", "9100"];
        let (sources, rest) = feeds::arguments(args.into_iter().map(str::to_owned)).unwrap();
        assert_eq!(
            (sources[0].name.as_str(), rest.as_slice()),
            ("team", &["--port".to_owned(), "9100".to_owned()][..])
        );
        // A feed is no setting: what is left is all that the settings come to know.
        let mut given = options(rest.into_iter()).unwrap().unwrap();
        assert_eq!(Value::Object(given.clone()), json!({"port": 9100}));
        keep_apart(&mut given);
        assert_eq!(given["file"], json!(data_dir().map(|data| data.join("gruve/canvas-feeds.json"))));
        assert_ne!(given["file"], json!(default_file().expect("a home")));
        // A file that was asked for, or none, is left alone.
        for mut asked in [
            Values::from_iter([("file".to_owned(), json!("elsewhere.json"))]),
            Values::from_iter([("file".to_owned(), Value::Null)]),
        ] {
            let before = asked.clone();
            keep_apart(&mut asked);
            assert_eq!(asked, before);
        }
        assert!(feeds::arguments(["--feed".to_owned()].into_iter()).is_err());
        assert!(feeds::arguments(["--feed".to_owned(), "team".to_owned()].into_iter()).is_err());
    }
}
