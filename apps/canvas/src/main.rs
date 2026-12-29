//! GRUVE Canvas: a viewport a voice assistant can paint on while you talk to it.

mod assistant;
mod browser;
mod embed;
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
  --file PATH          keep the canvas here (default $XDG_DATA_HOME/gruve/canvas.json)
  --no-file            do not save anything
  --assistant PROGRAM  NeoPi or OMP (default: the first of npi-nightly, npi, neopi and omp on PATH)
  --no-assistant       start without one; the canvas can still be used by hand
  --model NAME         the assistant's model (default: the one NeoPi is set to)
  --thinking LEVEL     how long it may think before it answers (default low)
  --voice ENGINE       say aloud what the assistant says: `phonon`, or a program and its arguments
  --web DIR            serve the viewport's files from DIR, to work on them without rebuilding
  --browser PROGRAM    an experiment: a private browser for pages on a board; needs --page, and --file or --no-file
  --page NAME=URL      a page for that browser, at most two; more origins it may go to follow after commas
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
    /// Browser lane: the switch for pages on a board. Off without `--browser`.
    browser: Option<PathBuf>,
    pages: Vec<browser::Site>,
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
        browser: None,
        pages: Vec::new(),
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
            "--browser" => options.browser = Some(value()?.into()),
            "--page" => options.pages.push(browser::site(&value()?)?),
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

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let Some(options) = options(std::env::args().skip(1))? else {
        print!("{USAGE}");
        return Ok(());
    };
    // Browser lane: checked before anything is opened, turned on before the guide is written.
    let pages = browser::setup(options.browser, options.pages, options.file == default_file())?;
    let hub = Arc::new(hub::Hub::open(options.file)?);
    let browser = hub.browser.clone();
    if let Some(setup) = pages {
        browser.start(setup)?;
    }
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, options.port));
    let listener =
        tokio::net::TcpListener::bind(address).await.with_context(|| format!("cannot listen on {address}"))?;
    let instructions = assistant::instructions();
    let launch = options.assistant.map(|program| Launch {
        program,
        model: options.model,
        thinking: options.thinking,
        instructions,
    });
    let voice = options.voice.map(|command| Arc::new(Voice::start(hub.clone(), command)));
    let assistant = launch.map(|launch| Assistant::start(hub.clone(), voice.clone(), launch));
    let app = Arc::new(server::App { hub, assistant, voice, web: options.web, pages: server::Pages::default() });
    println!("GRUVE Canvas: http://{}{}", listener.local_addr()?, browser.mark());
    let stop = async {
        // Part keep (browser lane): with pages, being asked to end is also a reason to stop and clean up.
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {},
            () = crate::browser::life::asked_to_end(&browser) => {},
        }
    };
    // Open viewports keep their connection forever, so stop without waiting for them.
    let ended = tokio::select! {
        result = axum::serve(listener, server::router(app)) => result.context("the server stopped"),
        () = stop => Ok(()),
    };
    // Part keep (browser lane): the shutdown phase. No browser process and no profile folder stay behind.
    browser.end().await;
    ended
}
