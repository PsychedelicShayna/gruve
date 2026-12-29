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
mod stage;
mod text;
mod viewport;
mod voice;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, bail};

use assistant::{Assistant, Launch};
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
  --voice ENGINE       say aloud what the assistant says: `phonon`, or a program and its arguments
  --web DIR            serve the viewport's files from DIR, to work on them without rebuilding
  --feed NAME=PROGRAM  an experiment: show the messages that PROGRAM prints as the feed NAME (feeds/README.md)
";

struct Options {
    port: u16,
    file: Option<PathBuf>,
    web: Option<PathBuf>,
    assistant: Option<PathBuf>,
    model: Option<String>,
    thinking: String,
    /// The speech engine's command line.
    voice: Option<Vec<String>>,
    /// chats (store): the feeds to start. None is the experiment switched off.
    feeds: Vec<feeds::Source>,
}

/// `None` when help was asked for.
fn options(mut args: impl Iterator<Item = String>) -> anyhow::Result<Option<Options>> {
    let mut options = Options {
        port: 8790,
        file: default_file(),
        web: None,
        assistant: Launch::find_program(),
        model: None,
        thinking: "low".into(),
        voice: None,
        feeds: Vec::new(),
    };
    while let Some(arg) = args.next() {
        let mut value = || args.next().with_context(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--port" => options.port = value()?.parse().context("--port needs a number")?,
            "--file" => options.file = Some(value()?.into()),
            "--no-file" => options.file = None,
            "--assistant" => options.assistant = Some(value()?.into()),
            "--no-assistant" => options.assistant = None,
            "--model" => options.model = Some(value()?),
            "--thinking" => options.thinking = value()?,
            "--voice" => options.voice = Some(voice::command(&value()?)?),
            "--web" => options.web = Some(value()?.into()),
            "--feed" => options.feeds.push(feeds::flag(&value()?)?), // chats (store)
            "-h" | "--help" => return Ok(None),
            _ => bail!("unknown option {arg}\n\n{USAGE}"),
        }
    }
    // chats (store): a canvas with feeds can come to hold what a version without them cannot open, so it keeps away
    // from the everyday file.
    if !options.feeds.is_empty() && options.file == default_file() {
        options.file = data_dir().map(|data| data.join("gruve/canvas-feeds.json"));
    }
    Ok(Some(options))
}

fn default_file() -> Option<PathBuf> {
    Some(data_dir()?.join("gruve/canvas.json"))
}

/// Where programs keep their data for this person.
fn data_dir() -> Option<PathBuf> {
    let set = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    set("XDG_DATA_HOME").or_else(|| Some(set("HOME")?.join(".local/share")))
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let Some(options) = options(std::env::args().skip(1))? else {
        print!("{USAGE}");
        return Ok(());
    };
    assets::keep_beside(options.file.as_deref());
    let hub = Arc::new(hub::Hub::open(options.file)?);
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, options.port));
    let listener =
        tokio::net::TcpListener::bind(address).await.with_context(|| format!("cannot listen on {address}"))?;
    feeds::start(&hub, options.feeds); // chats (store)
    let instructions = assistant::instructions() + &assistant::chat_tools::guide(&hub.feeds()); // chats (tools)
    let launch = options.assistant.map(|program| Launch {
        program,
        model: options.model,
        thinking: options.thinking,
        instructions,
    });
    let voice = options.voice.map(|command| Arc::new(Voice::start(hub.clone(), command)));
    let assistant = launch.map(|launch| Assistant::start(hub.clone(), voice.clone(), launch));
    let app = Arc::new(server::App { hub, assistant, voice, web: options.web, pages: server::Pages::default() });
    println!("GRUVE Canvas: http://{}", listener.local_addr()?);
    let stop = async {
        let _ = tokio::signal::ctrl_c().await;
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

    fn parsed(arguments: &[&str]) -> Options {
        options(arguments.iter().map(|argument| argument.to_string())).unwrap().unwrap()
    }

    /// chats (store): the experiment is off unless a feed is named, and then the everyday canvas is not the default.
    #[test]
    fn a_feed_keeps_the_canvas_away_from_the_everyday_file() {
        let plain = parsed(&[]);
        assert!(plain.feeds.is_empty());
        assert_eq!(plain.file, default_file());
        let with = parsed(&["--feed", "team=bun played.js day.jsonl"]);
        assert_eq!(with.feeds[0].name, "team");
        assert_eq!(with.file, data_dir().map(|data| data.join("gruve/canvas-feeds.json")));
        assert!(with.file.is_none() || with.file != default_file());
        let named = parsed(&["--feed", "team=bun played.js", "--file", "elsewhere.json"]);
        assert_eq!(named.file, Some("elsewhere.json".into()));
        assert_eq!(parsed(&["--feed", "team=bun played.js", "--no-file"]).file, None);
    }
}
