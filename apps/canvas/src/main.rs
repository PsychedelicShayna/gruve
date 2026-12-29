//! GRUVE Canvas: a viewport a voice assistant can paint on while you talk to it.

mod assistant;
mod hub;
mod modules;
mod names;
mod news;
mod path;
mod permissions;
mod scene;
mod schema;
mod server;
mod stage;
mod text;
mod voice;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, bail};

use assistant::{Assistant, Launch};
use permissions::{Authority, Decision, Kind};
use voice::Voice;

const USAGE: &str = "\
gruve-canvas: a viewport a voice assistant can paint on while you talk to it

usage: gruve-canvas [options]

  --port N             listen on 127.0.0.1:N (default 8790)
  --file PATH          keep the canvas here (default $XDG_DATA_HOME/gruve/canvas.json)
  --no-file            do not save anything
  --assistant PROGRAM  NeoPi or OMP (default: the first of npi-nightly, npi, neopi and omp on PATH)
  --no-assistant       start without one; the canvas can still be used by hand
  --model NAME         the assistant's model (default: the one NeoPi is set to)
  --thinking LEVEL     how long it may think before it answers (default low)
  --grant KIND=LEVEL   what the assistant may do: allow, ask or deny for paint, canvases, external, shell and messages
                       (default: it paints on this canvas and nothing else). Kept in
                       $XDG_CONFIG_HOME/gruve/canvas-permissions.json, and nowhere with --no-file
  --voice ENGINE       say aloud what the assistant says: `phonon`, or a program and its arguments
  --web DIR            serve the viewport's files from DIR, to work on them without rebuilding
";

struct Options {
    port: u16,
    file: Option<PathBuf>,
    web: Option<PathBuf>,
    assistant: Option<PathBuf>,
    model: Option<String>,
    thinking: String,
    grants: Vec<(Kind, Decision)>,
    /// The speech engine's command line.
    voice: Option<Vec<String>>,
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
        grants: vec![],
        voice: None,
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
            "--grant" => options.grants.push(permissions::grant(&value()?)?),
            "--voice" => options.voice = Some(voice::command(&value()?)?),
            "--web" => options.web = Some(value()?.into()),
            "-h" | "--help" => return Ok(None),
            _ => bail!("unknown option {arg}\n\n{USAGE}"),
        }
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

/// Where programs keep this person's settings.
fn config_dir() -> Option<PathBuf> {
    let set = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    set("XDG_CONFIG_HOME").or_else(|| Some(set("HOME")?.join(".config")))
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let Some(options) = options(std::env::args().skip(1))? else {
        print!("{USAGE}");
        return Ok(());
    };
    // Before the canvas is opened, so that a canvas file that is in the way of the policy is not even read.
    let permissions = permissions::place(options.file.as_deref(), config_dir())?;
    let hub = Arc::new(hub::Hub::open(options.file)?);
    let authority = Authority::open(permissions, hub.clone());
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, options.port));
    let listener =
        tokio::net::TcpListener::bind(address).await.with_context(|| format!("cannot listen on {address}"))?;
    // Only now, because these are kept: a canvas that could not start must not have changed what is allowed.
    options.grants.into_iter().for_each(|(kind, level)| authority.set(kind, level));
    let instructions = assistant::instructions();
    let launch = options.assistant.map(|program| Launch {
        program,
        model: options.model,
        thinking: options.thinking,
        instructions,
    });
    let voice = options.voice.map(|command| Arc::new(Voice::start(hub.clone(), command)));
    let assistant = launch.map(|launch| Assistant::start(hub.clone(), voice.clone(), authority.clone(), launch));
    let (web, pages) = (options.web, server::Pages::default());
    let app = Arc::new(server::App { hub, assistant, voice, authority, web, pages });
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
