//! GRUVE Canvas: a viewport a voice assistant can paint on while you talk to it.

mod hub;
mod modules;
mod scene;
mod schema;
mod server;
mod stage;
mod text;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, bail};

const USAGE: &str = "\
gruve-canvas: a viewport a voice assistant can paint on while you talk to it

usage: gruve-canvas [--port N] [--file PATH | --no-file] [--web DIR]

  --port N     listen on 127.0.0.1:N (default 8790)
  --file PATH  keep the canvas here (default $XDG_DATA_HOME/gruve/canvas.json)
  --no-file    do not save anything
  --web DIR    serve the viewport's files from DIR, to work on them without rebuilding
";

struct Options {
    port: u16,
    file: Option<PathBuf>,
    web: Option<PathBuf>,
}

/// `None` when help was asked for.
fn options(mut args: impl Iterator<Item = String>) -> anyhow::Result<Option<Options>> {
    let mut options = Options { port: 8790, file: default_file(), web: None };
    while let Some(arg) = args.next() {
        let mut value = || args.next().with_context(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--port" => options.port = value()?.parse().context("--port needs a number")?,
            "--file" => options.file = Some(value()?.into()),
            "--no-file" => options.file = None,
            "--web" => options.web = Some(value()?.into()),
            "-h" | "--help" => return Ok(None),
            _ => bail!("unknown option {arg}\n\n{USAGE}"),
        }
    }
    Ok(Some(options))
}

fn default_file() -> Option<PathBuf> {
    let set = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let data = set("XDG_DATA_HOME").or_else(|| Some(set("HOME")?.join(".local/share")))?;
    Some(data.join("gruve/canvas.json"))
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let Some(options) = options(std::env::args().skip(1))? else {
        print!("{USAGE}");
        return Ok(());
    };
    let app = Arc::new(server::App { hub: hub::Hub::open(options.file)?, web: options.web });
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, options.port));
    let listener =
        tokio::net::TcpListener::bind(address).await.with_context(|| format!("cannot listen on {address}"))?;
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
